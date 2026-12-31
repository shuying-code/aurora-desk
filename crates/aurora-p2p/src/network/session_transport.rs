//! 控制端会话 WebSocket 传输连接器（对应 Java 工程中的 `infrastructure.network` 层）。

use anyhow::{anyhow, bail, Context, Result};
use crate::network::{
    connect_with_preference, relay_preferences, IpFamily, RelayChoice, RelayEndpoint,
};
use aurora_proto::proto::{RelayClientMessage, RelayServerMessage, DEFAULT_PORT, MAX_WS_MESSAGE};
use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use tokio::net::TcpStream;
use tokio_tungstenite::{tungstenite::Message, MaybeTlsStream, WebSocketStream};

pub type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

const CONNECT_BUDGET: std::time::Duration = std::time::Duration::from_secs(11);
const SEND_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(8);

pub fn websocket_url(input: &str) -> Result<String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        bail!("中继地址不能为空");
    }
    let base = if let Some(rest) = trimmed.strip_prefix("https://") {
        format!("wss://{rest}")
    } else if let Some(rest) = trimmed.strip_prefix("http://") {
        format!("ws://{rest}")
    } else if trimmed.starts_with("ws://") || trimmed.starts_with("wss://") {
        trimmed.to_string()
    } else {
        // 裸地址：直接填服务端 IP/域名（可带端口），不带端口时补默认 8765。
        // 裸 IPv6 字面量（如 `::1`）需要补方括号才能成为合法 authority。
        let bare = if trimmed.starts_with('[') && trimmed.ends_with(']') {
            format!("{trimmed}:{DEFAULT_PORT}")
        } else if trimmed.parse::<std::net::Ipv6Addr>().is_ok() {
            format!("[{trimmed}]:{DEFAULT_PORT}")
        } else if trimmed.contains(':') {
            trimmed.to_string()
        } else {
            format!("{trimmed}:{DEFAULT_PORT}")
        };
        format!("ws://{bare}")
    };
    let mut url = base.trim_end_matches('/').to_string();
    if !url.contains("/ws") {
        url.push_str("/ws");
    }
    Ok(url)
}

/// 从用户输入中提取裸中继主机名（IP 或域名）。
///
/// 桌面客户端仅要求填写中继服务器 IP；WebSocket 协议头、端口与 `/ws` 路径由与中继默认监听地址
/// 共享的 [`DEFAULT_PORT`] 自动补全。完整 `ws://`/`wss://` URL 仍被兼容接受，
/// 但显示与存储时仅保留主机名。
pub fn relay_host(input: &str) -> Result<String> {
    let url = websocket_url(input)?;
    let (_, endpoint) =
        RelayEndpoint::from_url(&url).with_context(|| format!("无效的中继服务器 IP: {url}"))?;
    Ok(endpoint.host().to_string())
}

pub async fn connect_relay(input: &str) -> Result<(Ws, RelayChoice, RelayEndpoint)> {
    connect_relay_with_preference(input, None).await
}

pub async fn connect_relay_with_preference(
    input: &str,
    preferred: Option<IpFamily>,
) -> Result<(Ws, RelayChoice, RelayEndpoint)> {
    let url = websocket_url(input)?;
    let (mut request, endpoint) =
        RelayEndpoint::from_url(&url).with_context(|| format!("无效的中继地址: {url}"))?;
    request.headers_mut().insert(
        "User-Agent",
        "AuroraDesk/0.1".parse().expect("static header"),
    );
    let config = tokio_tungstenite::tungstenite::protocol::WebSocketConfig::default()
        .max_message_size(Some(MAX_WS_MESSAGE))
        .max_frame_size(Some(MAX_WS_MESSAGE))
        .read_buffer_size(1024 * 1024)
        .write_buffer_size(512 * 1024)
        .max_write_buffer_size(16 * 1024 * 1024);
    let (ws, choice) = connect_with_preference(
        &endpoint,
        Some(config),
        request,
        CONNECT_BUDGET,
        Some(relay_preferences()),
        preferred,
    )
    .await
    .with_context(|| format!("无法连接中继 {url}"))?;
    let _ = ws.get_ref().get_ref().set_nodelay(true);
    log::info!(
        "relay route: {} {} rtt={:?} alt={:?} ({})",
        choice.family.as_str(),
        choice.remote,
        choice.rtt_ms,
        choice.alternative_rtt_ms,
        choice.reason
    );
    Ok((ws, choice, endpoint))
}

pub async fn recv_relay(ws: &mut Ws) -> Result<RelayServerMessage> {
    loop {
        let message = ws.next().await.ok_or_else(|| anyhow!("中继连接已关闭"))??;
        match message {
            Message::Text(text) => {
                let parsed = serde_json::from_str(text.as_str()).context("中继消息格式错误")?;
                return Ok(parsed);
            }
            Message::Binary(data) => {
                if data.len() > MAX_WS_MESSAGE {
                    bail!("中继消息过大");
                }
                return Ok(RelayServerMessage::Payload {
                    data: data.to_vec(),
                });
            }
            Message::Ping(data) => {
                tokio::time::timeout(SEND_TIMEOUT, ws.send(Message::Pong(data)))
                    .await
                    .context("回复中继心跳超时")??;
            }
            Message::Pong(_) => {}
            Message::Close(frame) => {
                let reason = frame
                    .map(|f| f.reason.to_string())
                    .unwrap_or_else(|| "对端关闭".into());
                bail!("中继连接关闭: {reason}");
            }
            Message::Frame(_) => {}
        }
    }
}

pub async fn send_relay(ws: &mut Ws, message: &RelayClientMessage) -> Result<()> {
    let text = serde_json::to_string(message)?;
    if text.len() > MAX_WS_MESSAGE {
        bail!("中继消息过大");
    }
    ws.send(Message::text(text)).await?;
    Ok(())
}

pub async fn send_payload(ws: &mut Ws, data: Vec<u8>) -> Result<()> {
    if data.len() > MAX_WS_MESSAGE {
        bail!("中继消息过大");
    }
    ws.send(Message::Binary(Bytes::from(data))).await?;
    Ok(())
}

pub struct RelayWire {
    pub ws: Ws,
    connection_failed: bool,
}

impl RelayWire {
    pub fn new(ws: Ws) -> Self {
        Self {
            ws,
            connection_failed: false,
        }
    }

    pub fn connection_failed(&self) -> bool {
        self.connection_failed
    }

    pub async fn send_payload(&mut self, data: Vec<u8>) -> Result<()> {
        if self.connection_failed {
            bail!("中继写入已中断");
        }
        let result = tokio::time::timeout(SEND_TIMEOUT, send_payload(&mut self.ws, data))
            .await
            .context("发送中继消息超时")
            .and_then(|sent| sent);
        // 发送失败可能已消耗 Noise nonce 或写入了部分帧数据。
        self.connection_failed = result.is_err();
        result
    }

    pub async fn recv_payload(&mut self) -> Result<Vec<u8>> {
        loop {
            let event = recv_relay(&mut self.ws).await.inspect_err(|_| {
                self.connection_failed = true;
            })?;
            match event {
                RelayServerMessage::Payload { data } => return Ok(data),
                RelayServerMessage::Error { error } => {
                    bail!("中继拒绝: {error:?}");
                }
                RelayServerMessage::PeerLeft => {
                    bail!("对端已离开房间");
                }
                RelayServerMessage::Pong => {}
                _ => {}
            }
        }
    }

    pub async fn into_inner(self) -> Ws {
        self.ws
    }
}

#[async_trait::async_trait]
impl aurora_proto::proto::MessageWire for RelayWire {
    async fn send(&mut self, data: Vec<u8>) -> Result<(), aurora_proto::proto::ProtoError> {
        self.send_payload(data)
            .await
            .map_err(|err| aurora_proto::proto::ProtoError::Protocol(err.to_string()))
    }

    async fn recv(&mut self) -> Result<Vec<u8>, aurora_proto::proto::ProtoError> {
        self.recv_payload()
            .await
            .map_err(|err| aurora_proto::proto::ProtoError::Protocol(err.to_string()))
    }
}

pub async fn join_room(ws: &mut Ws, code: &str) -> Result<()> {
    let join = RelayClientMessage::Join {
        code: code.to_string(),
    };
    tokio::time::timeout(SEND_TIMEOUT, send_relay(ws, &join))
        .await
        .context("发送加入会话请求超时")??;
    let timeout = tokio::time::timeout(std::time::Duration::from_secs(10), recv_relay(ws));
    match timeout.await {
        Ok(Ok(RelayServerMessage::Joined { .. })) => Ok(()),
        Ok(Ok(RelayServerMessage::Error { error })) => bail!("无法加入会话: {error:?}"),
        Ok(Ok(_)) => bail!("中继返回了意外的消息"),
        Ok(Err(error)) => Err(error),
        Err(_) => bail!("加入房间超时"),
    }
}

pub fn default_relay() -> String {
    format!("ws://127.0.0.1:{DEFAULT_PORT}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relay_urls_are_normalized() {
        assert_eq!(
            websocket_url("127.0.0.1:8765").unwrap(),
            "ws://127.0.0.1:8765/ws"
        );
        assert_eq!(
            websocket_url("127.0.0.1").unwrap(),
            "ws://127.0.0.1:8765/ws"
        );
        assert_eq!(
            websocket_url("192.168.1.10:18765").unwrap(),
            "ws://192.168.1.10:18765/ws"
        );
        assert_eq!(
            websocket_url("desk.example.com").unwrap(),
            "ws://desk.example.com:8765/ws"
        );
        assert_eq!(websocket_url("::1").unwrap(), "ws://[::1]:8765/ws");
        assert_eq!(websocket_url("[::1]").unwrap(), "ws://[::1]:8765/ws");
        assert_eq!(websocket_url("[::1]:8765").unwrap(), "ws://[::1]:8765/ws");
        assert_eq!(
            websocket_url("http://example.com").unwrap(),
            "ws://example.com/ws"
        );
        assert_eq!(
            websocket_url("https://example.com/base/").unwrap(),
            "wss://example.com/base/ws"
        );
        assert_eq!(
            websocket_url("wss://example.com/ws").unwrap(),
            "wss://example.com/ws"
        );
        assert!(websocket_url("   ").is_err());
    }

    #[test]
    fn relay_host_accepts_ip_and_legacy_urls() {
        assert_eq!(relay_host("192.168.1.10").unwrap(), "192.168.1.10");
        assert_eq!(relay_host(" 192.168.1.10:8765 ").unwrap(), "192.168.1.10");
        assert_eq!(
            relay_host("ws://192.168.1.10:8765/ws").unwrap(),
            "192.168.1.10"
        );
        assert_eq!(
            relay_host("wss://relay.example.com/ws").unwrap(),
            "relay.example.com"
        );
        assert_eq!(relay_host("::1").unwrap(), "::1");
        assert_eq!(relay_host("[::1]:8765").unwrap(), "::1");
        assert!(relay_host("   ").is_err());
    }
}
