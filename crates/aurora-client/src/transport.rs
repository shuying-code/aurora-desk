use anyhow::{anyhow, bail, Context, Result};
use aurora_net::{connect_evaluated, relay_preferences, RelayChoice, RelayEndpoint};
use aurora_proto::{RelayClientMessage, RelayServerMessage, DEFAULT_PORT, MAX_WS_MESSAGE};
use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use tokio::net::TcpStream;
use tokio_tungstenite::{tungstenite::Message, MaybeTlsStream, WebSocketStream};

pub type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// Budget for one evaluated connect (DNS + dual race + two pings). The caller
/// still wraps the whole call in its own timeout.
const CONNECT_BUDGET: std::time::Duration = std::time::Duration::from_secs(11);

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
        format!("ws://{trimmed}")
    };
    let mut url = base.trim_end_matches('/').to_string();
    if !url.contains("/ws") {
        url.push_str("/ws");
    }
    Ok(url)
}

pub async fn connect_relay(input: &str) -> Result<(Ws, RelayChoice, RelayEndpoint)> {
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
        .read_buffer_size(256 * 1024)
        .write_buffer_size(64 * 1024)
        .max_write_buffer_size(2 * 1024 * 1024);
    let (ws, choice) = connect_evaluated(
        &endpoint,
        Some(config),
        request,
        CONNECT_BUDGET,
        Some(relay_preferences()),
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
                ws.send(Message::Pong(data)).await?;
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
}

impl RelayWire {
    pub fn new(ws: Ws) -> Self {
        Self { ws }
    }

    pub async fn send_payload(&mut self, data: Vec<u8>) -> Result<()> {
        send_payload(&mut self.ws, data).await
    }

    pub async fn recv_payload(&mut self) -> Result<Vec<u8>> {
        loop {
            match recv_relay(&mut self.ws).await? {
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

pub async fn join_room(ws: &mut Ws, code: &str) -> Result<()> {
    send_relay(
        ws,
        &RelayClientMessage::Join {
            code: code.to_string(),
        },
    )
    .await?;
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
}
