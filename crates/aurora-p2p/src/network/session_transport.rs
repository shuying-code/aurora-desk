//! 控制端会话 WebSocket 传输连接器（对应 Java 工程中的 `infrastructure.network` 层）。

use anyhow::{anyhow, bail, Context, Result}; // 引入模块 anyhow::
use crate::network::{ // 引入模块 crate::network::
    connect_with_preference, relay_preferences, IpFamily, RelayChoice, RelayEndpoint, // 执行语句
}; // 结束代码块
use aurora_proto::proto::{RelayClientMessage, RelayServerMessage, DEFAULT_PORT, MAX_WS_MESSAGE}; // 引入模块 aurora_proto::proto::
use bytes::Bytes; // 引入模块 bytes::Bytes
use futures_util::{SinkExt, StreamExt}; // 引入模块 futures_util::
use tokio::net::TcpStream; // 引入模块 tokio::net::TcpStream
use tokio_tungstenite::{tungstenite::Message, MaybeTlsStream, WebSocketStream}; // 引入模块 tokio_tungstenite::

pub type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>; // 定义类型别名 Ws

const CONNECT_BUDGET: std::time::Duration = std::time::Duration::from_secs(11); // 定义常量 CONNECT_BUDGET
const SEND_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(8); // 定义常量 SEND_TIMEOUT

pub fn websocket_url(input: &str) -> Result<String> { // 定义公开函数 websocket_url
    let trimmed = input.trim(); // 绑定变量 trimmed
    if trimmed.is_empty() { // 条件判断
        bail!("中继地址不能为空"); // 立即返回错误
    } // 结束代码块
    let base = if let Some(rest) = trimmed.strip_prefix("https://") { // 绑定变量 base
        format!("wss://{rest}") // 格式化字符串
    } else if let Some(rest) = trimmed.strip_prefix("http://") { // 否则若满足条件
        format!("ws://{rest}") // 格式化字符串
    } else if trimmed.starts_with("ws://") || trimmed.starts_with("wss://") { // 否则若满足条件
        trimmed.to_string() // 执行语句
    } else { // 否则分支
        // 裸地址：直接填服务端 IP/域名（可带端口），不带端口时补默认 8765。
        // 裸 IPv6 字面量（如 `::1`）需要补方括号才能成为合法 authority。
        let bare = if trimmed.starts_with('[') && trimmed.ends_with(']') { // 绑定变量 bare
            format!("{trimmed}:{DEFAULT_PORT}") // 格式化字符串
        } else if trimmed.parse::<std::net::Ipv6Addr>().is_ok() { // 否则若满足条件
            format!("[{trimmed}]:{DEFAULT_PORT}") // 格式化字符串
        } else if trimmed.contains(':') { // 否则若满足条件
            trimmed.to_string() // 执行语句
        } else { // 否则分支
            format!("{trimmed}:{DEFAULT_PORT}") // 格式化字符串
        }; // 结束代码块
        format!("ws://{bare}") // 格式化字符串
    }; // 结束代码块
    let mut url = base.trim_end_matches('/').to_string(); // 声明可变变量 url
    if !url.contains("/ws") { // 条件判断
        url.push_str("/ws"); // 执行语句
    } // 结束代码块
    Ok(url) // 返回成功结果
} // 结束代码块

/// 从用户输入中提取裸中继主机名（IP 或域名）。
///
/// 桌面客户端仅要求填写中继服务器 IP；WebSocket 协议头、端口与 `/ws` 路径由与中继默认监听地址
/// 共享的 [`DEFAULT_PORT`] 自动补全。完整 `ws://`/`wss://` URL 仍被兼容接受，
/// 但显示与存储时仅保留主机名。
pub fn relay_host(input: &str) -> Result<String> { // 定义公开函数 relay_host
    let url = websocket_url(input)?; // 绑定变量 url
    let (_, endpoint) = // 解构绑定变量
        RelayEndpoint::from_url(&url).with_context(|| format!("无效的中继服务器 IP: {url}"))?; // 错误向上传播
    Ok(endpoint.host().to_string()) // 返回成功结果
} // 结束代码块

pub async fn connect_relay(input: &str) -> Result<(Ws, RelayChoice, RelayEndpoint)> { // 定义公开异步函数 connect_relay
    connect_relay_with_preference(input, None).await // 调用 connect_relay_with_preference
} // 结束代码块

pub async fn connect_relay_with_preference( // 定义公开异步函数 connect_relay_with_preference
    input: &str, // 字段/参数 input
    preferred: Option<IpFamily>, // 字段/参数 preferred
) -> Result<(Ws, RelayChoice, RelayEndpoint)> { // 执行语句
    let url = websocket_url(input)?; // 绑定变量 url
    let (mut request, endpoint) = // 解构绑定变量
        RelayEndpoint::from_url(&url).with_context(|| format!("无效的中继地址: {url}"))?; // 错误向上传播
    request.headers_mut().insert( // 执行语句
        "User-Agent", // 执行语句
        "AuroraDesk/0.1".parse().expect("static header"), // 执行语句
    ); // 执行语句
    let config = tokio_tungstenite::tungstenite::protocol::WebSocketConfig::default() // 绑定变量 config
        .max_message_size(Some(MAX_WS_MESSAGE)) // 调用方法 max_message_size
        .max_frame_size(Some(MAX_WS_MESSAGE)) // 调用方法 max_frame_size
        .read_buffer_size(1024 * 1024) // 调用方法 read_buffer_size
        .write_buffer_size(512 * 1024) // 调用方法 write_buffer_size
        .max_write_buffer_size(16 * 1024 * 1024); // 调用方法 max_write_buffer_size
    let (ws, choice) = connect_with_preference( // 解构绑定变量
        &endpoint, // 执行语句
        Some(config), // 构造有值选项
        request, // 传入或列举 request
        CONNECT_BUDGET, // 构造或分支 CONNECT_BUDGET
        Some(relay_preferences()), // 构造有值选项
        preferred, // 传入或列举 preferred
    ) // 结束代码块
    .await // 等待异步操作完成
    .with_context(|| format!("无法连接中继 {url}"))?; // 错误处理与转换
    let _ = ws.get_ref().get_ref().set_nodelay(true); // 绑定变量 _
    log::info!( // 字段/参数 log
        "relay route: {} {} rtt={:?} alt={:?} ({})", // 执行语句
        choice.family.as_str(), // 执行语句
        choice.remote, // 执行语句
        choice.rtt_ms, // 执行语句
        choice.alternative_rtt_ms, // 执行语句
        choice.reason // 执行语句
    ); // 执行语句
    Ok((ws, choice, endpoint)) // 返回成功结果
} // 结束代码块

pub async fn recv_relay(ws: &mut Ws) -> Result<RelayServerMessage> { // 定义公开异步函数 recv_relay
    loop { // 持续循环
        let message = ws.next().await.ok_or_else(|| anyhow!("中继连接已关闭"))??; // 绑定变量 message
        match message { // 模式匹配分支
            Message::Text(text) => { // 匹配分支处理
                let parsed = serde_json::from_str(text.as_str()).context("中继消息格式错误")?; // 绑定变量 parsed
                return Ok(parsed); // 返回结果
            } // 结束代码块
            Message::Binary(data) => { // 匹配分支处理
                if data.len() > MAX_WS_MESSAGE { // 条件判断
                    bail!("中继消息过大"); // 立即返回错误
                } // 结束代码块
                return Ok(RelayServerMessage::Payload { // 返回结果
                    data: data.to_vec(), // 字段/参数 data
                }); // 结束代码块
            } // 结束代码块
            Message::Ping(data) => { // 匹配分支处理
                tokio::time::timeout(SEND_TIMEOUT, ws.send(Message::Pong(data))) // 字段/参数 tokio
                    .await // 等待异步操作完成
                    .context("回复中继心跳超时")??; // 错误处理与转换
            } // 结束代码块
            Message::Pong(_) => {} // 匹配分支处理
            Message::Close(frame) => { // 匹配分支处理
                let reason = frame // 绑定变量 reason
                    .map(|f| f.reason.to_string()) // 映射转换值
                    .unwrap_or_else(|| "对端关闭".into()); // 调用方法 unwrap_or_else
                bail!("中继连接关闭: {reason}"); // 立即返回错误
            } // 结束代码块
            Message::Frame(_) => {} // 匹配分支处理
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

pub async fn send_relay(ws: &mut Ws, message: &RelayClientMessage) -> Result<()> { // 定义公开异步函数 send_relay
    let text = serde_json::to_string(message)?; // 绑定变量 text
    if text.len() > MAX_WS_MESSAGE { // 条件判断
        bail!("中继消息过大"); // 立即返回错误
    } // 结束代码块
    ws.send(Message::text(text)).await?; // 错误向上传播
    Ok(()) // 返回成功结果
} // 结束代码块

pub async fn send_payload(ws: &mut Ws, data: Vec<u8>) -> Result<()> { // 定义公开异步函数 send_payload
    if data.len() > MAX_WS_MESSAGE { // 条件判断
        bail!("中继消息过大"); // 立即返回错误
    } // 结束代码块
    ws.send(Message::Binary(Bytes::from(data))).await?; // 错误向上传播
    Ok(()) // 返回成功结果
} // 结束代码块

pub struct RelayWire { // 定义结构体 RelayWire
    pub ws: Ws, // 字段/参数 ws
    connection_failed: bool, // 字段/参数 connection_failed
} // 结束代码块

impl RelayWire { // 实现方法或特征
    pub fn new(ws: Ws) -> Self { // 定义公开函数 new
        Self { // 构造或分支 Self
            ws, // 传入或列举 ws
            connection_failed: false, // 字段/参数 connection_failed
        } // 结束代码块
    } // 结束代码块

    pub fn connection_failed(&self) -> bool { // 定义公开函数 connection_failed
        self.connection_failed // 执行语句
    } // 结束代码块

    pub async fn send_payload(&mut self, data: Vec<u8>) -> Result<()> { // 定义公开异步函数 send_payload
        if self.connection_failed { // 条件判断
            bail!("中继写入已中断"); // 立即返回错误
        } // 结束代码块
        let result = tokio::time::timeout(SEND_TIMEOUT, send_payload(&mut self.ws, data)) // 绑定变量 result
            .await // 等待异步操作完成
            .context("发送中继消息超时") // 错误处理与转换
            .and_then(|sent| sent); // 映射转换值
        // 发送失败可能已消耗 Noise nonce 或写入了部分帧数据。
        self.connection_failed = result.is_err(); // 赋值 self.connection_failed
        result // 执行语句
    } // 结束代码块

    pub async fn recv_payload(&mut self) -> Result<Vec<u8>> { // 定义公开异步函数 recv_payload
        loop { // 持续循环
            let event = recv_relay(&mut self.ws).await.inspect_err(|_| { // 绑定变量 event
                self.connection_failed = true; // 赋值 self.connection_failed
            })?; // 错误向上传播
            match event { // 模式匹配分支
                RelayServerMessage::Payload { data } => return Ok(data), // 匹配分支处理
                RelayServerMessage::Error { error } => { // 匹配分支处理
                    bail!("中继拒绝: {error:?}"); // 立即返回错误
                } // 结束代码块
                RelayServerMessage::PeerLeft => { // 匹配分支处理
                    bail!("对端已离开房间"); // 立即返回错误
                } // 结束代码块
                RelayServerMessage::Pong => {} // 匹配分支处理
                _ => {} // 匹配分支处理
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块

    pub async fn into_inner(self) -> Ws { // 定义公开异步函数 into_inner
        self.ws // 执行语句
    } // 结束代码块
} // 结束代码块

#[async_trait::async_trait] // 启用异步特征支持
impl aurora_proto::proto::MessageWire for RelayWire { // 实现方法或特征
    async fn send(&mut self, data: Vec<u8>) -> Result<(), aurora_proto::proto::ProtoError> { // 定义异步函数 send
        self.send_payload(data) // 调用 send_payload
            .await // 等待异步操作完成
            .map_err(|err| aurora_proto::proto::ProtoError::Protocol(err.to_string())) // 错误处理与转换
    } // 结束代码块

    async fn recv(&mut self) -> Result<Vec<u8>, aurora_proto::proto::ProtoError> { // 定义异步函数 recv
        self.recv_payload() // 调用 recv_payload
            .await // 等待异步操作完成
            .map_err(|err| aurora_proto::proto::ProtoError::Protocol(err.to_string())) // 错误处理与转换
    } // 结束代码块
} // 结束代码块

pub async fn join_room(ws: &mut Ws, code: &str) -> Result<()> { // 定义公开异步函数 join_room
    let join = RelayClientMessage::Join { // 绑定变量 join
        code: code.to_string(), // 字段/参数 code
    }; // 结束代码块
    tokio::time::timeout(SEND_TIMEOUT, send_relay(ws, &join)) // 字段/参数 tokio
        .await // 等待异步操作完成
        .context("发送加入会话请求超时")??; // 错误处理与转换
    let timeout = tokio::time::timeout(std::time::Duration::from_secs(10), recv_relay(ws)); // 绑定变量 timeout
    match timeout.await { // 模式匹配分支
        Ok(Ok(RelayServerMessage::Joined { .. })) => Ok(()), // 返回成功结果
        Ok(Ok(RelayServerMessage::Error { error })) => bail!("无法加入会话: {error:?}"), // 返回成功结果
        Ok(Ok(_)) => bail!("中继返回了意外的消息"), // 返回成功结果
        Ok(Err(error)) => Err(error), // 返回成功结果
        Err(_) => bail!("加入房间超时"), // 返回错误结果
    } // 结束代码块
} // 结束代码块

pub fn default_relay() -> String { // 定义公开函数 default_relay
    format!("ws://127.0.0.1:{DEFAULT_PORT}") // 格式化字符串
} // 结束代码块

#[cfg(test)] // 仅测试环境编译
mod tests { // 声明子模块 tests
    use super::*; // 引入模块 super::*

    #[test] // 单元测试用例标记
    fn relay_urls_are_normalized() { // 定义函数 relay_urls_are_normalized
        assert_eq!( // 断言校验结果
            websocket_url("127.0.0.1:8765").unwrap(), // 调用 websocket_url
            "ws://127.0.0.1:8765/ws" // 执行语句
        ); // 执行语句
        assert_eq!( // 断言校验结果
            websocket_url("127.0.0.1").unwrap(), // 调用 websocket_url
            "ws://127.0.0.1:8765/ws" // 执行语句
        ); // 执行语句
        assert_eq!( // 断言校验结果
            websocket_url("192.168.1.10:18765").unwrap(), // 调用 websocket_url
            "ws://192.168.1.10:18765/ws" // 执行语句
        ); // 执行语句
        assert_eq!( // 断言校验结果
            websocket_url("desk.example.com").unwrap(), // 调用 websocket_url
            "ws://desk.example.com:8765/ws" // 执行语句
        ); // 执行语句
        assert_eq!(websocket_url("::1").unwrap(), "ws://[::1]:8765/ws"); // 断言校验结果
        assert_eq!(websocket_url("[::1]").unwrap(), "ws://[::1]:8765/ws"); // 断言校验结果
        assert_eq!(websocket_url("[::1]:8765").unwrap(), "ws://[::1]:8765/ws"); // 断言校验结果
        assert_eq!( // 断言校验结果
            websocket_url("http://example.com").unwrap(), // 调用 websocket_url
            "ws://example.com/ws" // 执行语句
        ); // 执行语句
        assert_eq!( // 断言校验结果
            websocket_url("https://example.com/base/").unwrap(), // 调用 websocket_url
            "wss://example.com/base/ws" // 执行语句
        ); // 执行语句
        assert_eq!( // 断言校验结果
            websocket_url("wss://example.com/ws").unwrap(), // 调用 websocket_url
            "wss://example.com/ws" // 执行语句
        ); // 执行语句
        assert!(websocket_url("   ").is_err()); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn relay_host_accepts_ip_and_legacy_urls() { // 定义函数 relay_host_accepts_ip_and_legacy_urls
        assert_eq!(relay_host("192.168.1.10").unwrap(), "192.168.1.10"); // 断言校验结果
        assert_eq!(relay_host(" 192.168.1.10:8765 ").unwrap(), "192.168.1.10"); // 断言校验结果
        assert_eq!( // 断言校验结果
            relay_host("ws://192.168.1.10:8765/ws").unwrap(), // 调用 relay_host
            "192.168.1.10" // 执行语句
        ); // 执行语句
        assert_eq!( // 断言校验结果
            relay_host("wss://relay.example.com/ws").unwrap(), // 调用 relay_host
            "relay.example.com" // 执行语句
        ); // 执行语句
        assert_eq!(relay_host("::1").unwrap(), "::1"); // 断言校验结果
        assert_eq!(relay_host("[::1]:8765").unwrap(), "::1"); // 断言校验结果
        assert!(relay_host("   ").is_err()); // 断言校验结果
    } // 结束代码块
} // 结束代码块
