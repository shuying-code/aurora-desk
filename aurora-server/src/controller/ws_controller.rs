//! WebSocket 传输接入层（对应 Java Netty Handler）。
//!
//! V2 低延迟核心优化：
//! 1. 连接本地缓存 `cached_target: Option<PeerHandle>`，转发热路径不再每分片抢全局锁查表；
//! 2. `touch_room` 按 `TOUCH_THROTTLE`（2s）节流，避免高频视频分片争抢写锁；
//! 3. `OUTBOUND_QUEUE = 16` 控制单连接缓冲区水位，减少 Bufferbloat。

use std::{net::SocketAddr, time::{Duration, Instant}}; // 引入模块 std::

use aurora_proto::proto::{ // 引入模块 aurora_proto::proto::
    redact_code, RelayClientMessage, RelayError, RelayServerMessage, MAX_WS_MESSAGE, // 执行语句
}; // 结束代码块
use axum::{ // 引入模块 axum::
    extract::{ // 字段/参数 extract
        connect_info::ConnectInfo, // 字段/参数 connect_info
        ws::{Message, WebSocket, WebSocketUpgrade}, // 字段/参数 ws
        State, // 构造或分支 State
    }, // 结束代码块
    http::{header, uri::Authority, HeaderMap, StatusCode, Uri}, // 字段/参数 http
    response::{IntoResponse, Response}, // 字段/参数 response
}; // 结束代码块
use bytes::Bytes; // 引入模块 bytes::Bytes
use futures_util::{SinkExt, StreamExt}; // 引入模块 futures_util::
use tokio::sync::mpsc; // 引入模块 tokio::sync::mpsc
use tracing::{debug, info}; // 引入模块 tracing::

use crate::{ // 引入模块 crate::
    config::{MAX_PAYLOAD_BYTES, OUTBOUND_QUEUE, TOUCH_THROTTLE}, // 字段/参数 config
    model::{PeerHandle, PeerOutbound, Role}, // 字段/参数 model
    repository::created, // 字段/参数 repository
    service::{notify_host_joined, refresh_target}, // 字段/参数 service
    controller::admin_controller::resolve_client_ip, // 字段/参数 controller
    AppState, // 构造或分支 AppState
}; // 结束代码块

pub async fn ws_handler( // 定义公开异步函数 ws_handler
    ws: WebSocketUpgrade, // 字段/参数 ws
    ConnectInfo(peer): ConnectInfo<SocketAddr>, // 调用 ConnectInfo
    headers: HeaderMap, // 字段/参数 headers
    State(state): State<AppState>, // 调用 State
) -> Response { // 执行语句
    if !websocket_origin_allowed(&headers, &state.allowed_origins) { // 条件判断
        return ( // 返回结果
            StatusCode::FORBIDDEN, // 执行语句
            "cross-origin WebSocket connections are not allowed", // 执行语句
        ) // 结束代码块
            .into_response(); // 调用方法 into_response
    } // 结束代码块
    let peer_ip = resolve_client_ip(peer.ip(), &headers, state.trust_proxy); // 绑定变量 peer_ip
    ws.max_message_size(MAX_WS_MESSAGE) // 执行语句
        .max_frame_size(MAX_WS_MESSAGE) // 调用方法 max_frame_size
        .on_upgrade(move |socket| handle_socket(socket, state, peer_ip)) // 调用方法 on_upgrade
} // 结束代码块

pub fn websocket_origin_allowed(headers: &HeaderMap, allowed_origins: &[String]) -> bool { // 定义公开函数 websocket_origin_allowed
    let Some(origin) = headers // 绑定变量 Some
        .get(header::ORIGIN) // 调用方法 get
        .and_then(|value| value.to_str().ok()) // 映射转换值
        .map(str::trim) // 映射转换值
        .filter(|value| !value.is_empty()) // 按条件过滤
    else { // 否则分支
        return true; // 返回结果
    }; // 结束代码块
    let normalized_origin = origin.trim_end_matches('/'); // 绑定变量 normalized_origin
    if allowed_origins.iter().any(|allowed| { // 条件判断
        allowed // 执行语句
            .trim_end_matches('/') // 调用方法 trim_end_matches
            .eq_ignore_ascii_case(normalized_origin) // 调用方法 eq_ignore_ascii_case
    }) { // 执行语句
        return true; // 返回结果
    } // 结束代码块
    let Some(host) = headers // 绑定变量 Some
        .get(header::HOST) // 调用方法 get
        .and_then(|value| value.to_str().ok()) // 映射转换值
    else { // 否则分支
        return false; // 返回结果
    }; // 结束代码块
    origin_matches_host(normalized_origin, host) // 调用 origin_matches_host
} // 结束代码块

fn origin_matches_host(origin: &str, host: &str) -> bool { // 定义函数 origin_matches_host
    let Ok(origin_uri) = origin.parse::<Uri>() else { // 绑定变量 Ok
        return false; // 返回结果
    }; // 结束代码块
    let (Some(scheme), Some(origin_host)) = (origin_uri.scheme_str(), origin_uri.host()) else { // 解构绑定变量
        return false; // 返回结果
    }; // 结束代码块
    let origin_port = origin_uri // 绑定变量 origin_port
        .port_u16() // 调用方法 port_u16
        .or_else(|| default_port_for_scheme(scheme)); // 调用方法 or_else
    let Ok(authority) = host.parse::<Authority>() else { // 绑定变量 Ok
        return false; // 返回结果
    }; // 结束代码块
    let host_name = trim_host_brackets(authority.host()); // 绑定变量 host_name
    if !host_name.eq_ignore_ascii_case(trim_host_brackets(origin_host)) { // 条件判断
        return false; // 返回结果
    } // 结束代码块
    let host_port = authority // 绑定变量 host_port
        .port_u16() // 调用方法 port_u16
        .or_else(|| default_port_for_scheme(scheme)); // 调用方法 or_else
    host_port == origin_port // 执行语句
} // 结束代码块

fn trim_host_brackets(host: &str) -> &str { // 定义函数 trim_host_brackets
    host.trim_matches(['[', ']']) // 执行语句
} // 结束代码块

fn default_port_for_scheme(scheme: &str) -> Option<u16> { // 定义函数 default_port_for_scheme
    if scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("wss") { // 条件判断
        Some(443) // 构造有值选项
    } else if scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("ws") { // 否则若满足条件
        Some(80) // 构造有值选项
    } else { // 否则分支
        None // 空选项值
    } // 结束代码块
} // 结束代码块

async fn handle_socket(socket: WebSocket, state: AppState, peer_ip: std::net::IpAddr) { // 定义异步函数 handle_socket
    let (mut sender, mut receiver) = socket.split(); // 解构绑定变量
    let (tx, rx) = mpsc::channel::<PeerOutbound>(OUTBOUND_QUEUE); // 解构绑定变量
    let mut writer = tokio::spawn(async move { // 声明可变变量 writer
        let mut rx = rx; // 声明可变变量 rx
        while let Some(first) = rx.recv().await { // 模式匹配循环
            let sent = tokio::time::timeout(Duration::from_secs(5), async { // 绑定变量 sent
                feed_peer_outbound(&mut sender, first).await?; // 调用 feed_peer_outbound
                for _ in 0..31 { // 遍历循环
                    match rx.try_recv() { // 模式匹配分支
                        Ok(next) => feed_peer_outbound(&mut sender, next).await?, // 返回成功结果
                        Err(_) => break, // 返回错误结果
                    } // 结束代码块
                } // 结束代码块
                sender.flush().await // 执行语句
            }) // 结束代码块
            .await; // 等待异步操作完成
            if !matches!(sent, Ok(Ok(()))) { // 条件判断
                break; // 跳出循环
            } // 结束代码块
        } // 结束代码块
    }); // 结束代码块

    let first = match next_json(&mut receiver, Duration::from_secs(15)).await { // 绑定变量 first
        Ok(message) => message, // 返回成功结果
        Err(reason) => { // 返回错误结果
            debug!(reason, "closing relay client before create/join"); // 记录运行日志
            let _ = tx // 绑定变量 _
                .send(PeerOutbound::Json(RelayServerMessage::Error { // 调用方法 send
                    error: RelayError::Protocol(reason), // 字段/参数 error
                })) // 执行语句
                .await; // 等待异步操作完成
            drop(tx); // 调用 drop
            let _ = writer.await; // 绑定变量 _
            return; // 返回结果
        } // 结束代码块
    }; // 结束代码块

    let registered = match first { // 绑定变量 registered
        RelayClientMessage::Create { code } => state // 匹配分支处理
            .store // 调用方法 store
            .create_room(&code, &tx, peer_ip, None) // 调用方法 create_room
            .map(|(code, peer)| (code, peer, Role::Host, true)), // 映射转换值
        RelayClientMessage::CreateShared { code, token } => state // 匹配分支处理
            .store // 调用方法 store
            .create_room(&code, &tx, peer_ip, Some(token)) // 调用方法 create_room
            .map(|(code, peer)| (code, peer, Role::Host, true)), // 映射转换值
        RelayClientMessage::AttachHost { code, token, slot } => state // 匹配分支处理
            .store // 调用方法 store
            .attach_host(&code, &tx, peer_ip, &token, slot) // 调用方法 attach_host
            .map(|(code, peer)| (code, peer, Role::Host, false)), // 映射转换值
        RelayClientMessage::Join { code } => state // 匹配分支处理
            .store // 调用方法 store
            .join_room(&code, &tx, peer_ip) // 调用方法 join_room
            .map(|(code, peer)| (code, peer, Role::Controller, true)), // 映射转换值
        _ => Err(RelayError::Protocol( // 匹配分支处理
            "first message must register or join a room".into(), // 执行语句
        )), // 执行语句
    }; // 结束代码块
    let (code, peer, role, needs_ack) = match registered { // 解构绑定变量
        Ok(registered) => registered, // 返回成功结果
        Err(error) => { // 返回错误结果
            let _ = tx // 绑定变量 _
                .send(PeerOutbound::Json(RelayServerMessage::Error { error })) // 调用方法 send
                .await; // 等待异步操作完成
            drop(tx); // 调用 drop
            let _ = writer.await; // 绑定变量 _
            return; // 返回结果
        } // 结束代码块
    }; // 结束代码块
    if needs_ack { // 条件判断
        let ack = match role { // 绑定变量 ack
            Role::Host => created(&code), // 匹配分支处理
            Role::Controller => RelayServerMessage::Joined { code: code.clone() }, // 匹配分支处理
        }; // 结束代码块
        if tx.send(PeerOutbound::Json(ack)).await.is_err() { // 条件判断
            state.store.leave_room(&code, role, peer.id); // 执行语句
            return; // 返回结果
        } // 结束代码块
    } // 结束代码块

    let peer_id = peer.id; // 绑定变量 peer_id
    info!(code = %redact_code(&code), role = role.as_str(), ip = %peer_ip, "peer joined room"); // 记录运行日志
    if matches!(role, Role::Controller) { // 条件判断
        notify_host_joined(&state.store, &code, peer_id).await; // 调用 notify_host_joined
    } // 结束代码块

    let result = tokio::select! { // 绑定变量 result
        result = run_peer(&state, &code, peer_id, role, &tx, &mut receiver) => result, // 匹配分支处理
        _ = &mut writer => { // 匹配分支处理
            state.store.leave_room(&code, role, peer_id); // 执行语句
            return; // 返回结果
        } // 结束代码块
    }; // 结束代码块
    state.store.leave_room(&code, role, peer_id); // 执行语句
    if let Err(error) = result { // 模式匹配条件分支
        debug!(code = %redact_code(&code), %error, "relay peer ended with error"); // 记录运行日志
    } // 结束代码块
    drop(peer); // 调用 drop
    drop(tx); // 调用 drop
    let _ = writer.await; // 绑定变量 _
    info!(code = %redact_code(&code), role = role.as_str(), "peer left room"); // 记录运行日志
} // 结束代码块

async fn run_peer( // 定义异步函数 run_peer
    state: &AppState, // 字段/参数 state
    code: &str, // 字段/参数 code
    peer_id: u64, // 字段/参数 peer_id
    role: Role, // 字段/参数 role
    tx: &mpsc::Sender<PeerOutbound>, // 字段/参数 tx
    receiver: &mut futures_util::stream::SplitStream<WebSocket>, // 字段/参数 receiver
) -> anyhow::Result<()> { // 执行语句
    let mut cached_target: Option<PeerHandle> = None; // 声明可变变量 cached_target
    let mut last_touch = Instant::now(); // 声明可变变量 last_touch
    loop { // 持续循环
        let message = match next_peer_message(receiver, Duration::from_secs(120)).await { // 绑定变量 message
            Ok(message) => message, // 返回成功结果
            Err(_) => return Ok(()), // 返回错误结果
        }; // 结束代码块
        match message { // 模式匹配分支
            PeerInput::Payload(data) => { // 匹配分支处理
                if data.len() > MAX_PAYLOAD_BYTES { // 条件判断
                    let _ = tx // 绑定变量 _
                        .send(PeerOutbound::Json(RelayServerMessage::Error { // 调用方法 send
                            error: RelayError::Protocol("payload too large".into()), // 字段/参数 error
                        })) // 执行语句
                        .await; // 等待异步操作完成
                    return Ok(()); // 返回结果
                } // 结束代码块
                forward_fast( // 调用 forward_fast
                    state, // 传入或列举 state
                    code, // 传入或列举 code
                    peer_id, // 传入或列举 peer_id
                    role, // 传入或列举 role
                    &mut cached_target, // 执行语句
                    PeerOutbound::Payload(data), // 执行语句
                ) // 结束代码块
                .await?; // 等待异步操作完成
                if last_touch.elapsed() >= TOUCH_THROTTLE { // 条件判断
                    state.store.touch_room(code); // 执行语句
                    last_touch = Instant::now(); // 赋值 last_touch
                } // 结束代码块
            } // 结束代码块
            PeerInput::Json(message) => match message { // 匹配分支处理
                RelayClientMessage::Payload { data } => { // 匹配分支处理
                    if data.len() > MAX_PAYLOAD_BYTES { // 条件判断
                        let _ = tx // 绑定变量 _
                            .send(PeerOutbound::Json(RelayServerMessage::Error { // 调用方法 send
                                error: RelayError::Protocol("payload too large".into()), // 字段/参数 error
                            })) // 执行语句
                            .await; // 等待异步操作完成
                        return Ok(()); // 返回结果
                    } // 结束代码块
                    forward_fast( // 调用 forward_fast
                        state, // 传入或列举 state
                        code, // 传入或列举 code
                        peer_id, // 传入或列举 peer_id
                        role, // 传入或列举 role
                        &mut cached_target, // 执行语句
                        PeerOutbound::Json(RelayServerMessage::Payload { data }), // 执行语句
                    ) // 结束代码块
                    .await?; // 等待异步操作完成
                    if last_touch.elapsed() >= TOUCH_THROTTLE { // 条件判断
                        state.store.touch_room(code); // 执行语句
                        last_touch = Instant::now(); // 赋值 last_touch
                    } // 结束代码块
                } // 结束代码块
                RelayClientMessage::Ping => { // 匹配分支处理
                    let _ = tx.send(PeerOutbound::Json(RelayServerMessage::Pong)).await; // 绑定变量 _
                    if !state.store.peer_is_present(code, role, peer_id) { // 条件判断
                        return Ok(()); // 返回结果
                    } // 结束代码块
                } // 结束代码块
                RelayClientMessage::Leave => return Ok(()), // 匹配分支处理
                RelayClientMessage::Create { .. } // 执行语句
                | RelayClientMessage::Join { .. } // 执行语句
                | RelayClientMessage::CreateShared { .. } // 执行语句
                | RelayClientMessage::AttachHost { .. } => { // 匹配分支处理
                    let _ = tx // 绑定变量 _
                        .send(PeerOutbound::Json(RelayServerMessage::Error { // 调用方法 send
                            error: RelayError::Protocol("already in a room".into()), // 字段/参数 error
                        })) // 执行语句
                        .await; // 等待异步操作完成
                } // 结束代码块
            }, // 结束代码块
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

/// 零热路径锁转发：优先复用本地缓存的对端句柄；发送失败时刷新一次缓存并校验房间存活。
async fn forward_fast( // 定义异步函数 forward_fast
    state: &AppState, // 字段/参数 state
    code: &str, // 字段/参数 code
    peer_id: u64, // 字段/参数 peer_id
    role: Role, // 字段/参数 role
    cached_target: &mut Option<PeerHandle>, // 字段/参数 cached_target
    message: PeerOutbound, // 字段/参数 message
) -> anyhow::Result<()> { // 执行语句
    if let Some(target) = cached_target.as_ref() { // 模式匹配条件分支
        match target.tx.send(message.clone()).await { // 模式匹配分支
            Ok(()) => return Ok(()), // 返回成功结果
            Err(_) => { // 返回错误结果
                *cached_target = None; // 赋值 *cached_target
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块
    if !state.store.peer_is_present(code, role, peer_id) { // 条件判断
        anyhow::bail!("peer removed from room"); // 立即返回错误
    } // 结束代码块
    let Some(fresh) = refresh_target(&state.store, code, role, peer_id) else { // 绑定变量 Some
        return Ok(()); // 返回结果
    }; // 结束代码块
    let send_res = fresh.tx.send(message).await; // 绑定变量 send_res
    if send_res.is_ok() { // 条件判断
        *cached_target = Some(fresh); // 赋值 *cached_target
        Ok(()) // 返回成功结果
    } else { // 否则分支
        anyhow::bail!("target peer left the room") // 立即返回错误
    } // 结束代码块
} // 结束代码块

async fn feed_peer_outbound( // 定义异步函数 feed_peer_outbound
    sender: &mut futures_util::stream::SplitSink<WebSocket, Message>, // 字段/参数 sender
    message: PeerOutbound, // 字段/参数 message
) -> Result<(), axum::Error> { // 执行语句
    match message { // 模式匹配分支
        PeerOutbound::Json(message) => { // 匹配分支处理
            let Ok(text) = serde_json::to_string(&message) else { // 绑定变量 Ok
                return Ok(()); // 返回结果
            }; // 结束代码块
            sender.feed(Message::text(text)).await // 执行语句
        } // 结束代码块
        PeerOutbound::Payload(data) => sender.feed(Message::Binary(data)).await, // 匹配分支处理
    } // 结束代码块
} // 结束代码块

async fn next_json( // 定义异步函数 next_json
    receiver: &mut futures_util::stream::SplitStream<WebSocket>, // 字段/参数 receiver
    timeout: Duration, // 字段/参数 timeout
) -> Result<RelayClientMessage, String> { // 执行语句
    let deadline = tokio::time::Instant::now() + timeout; // 绑定变量 deadline
    loop { // 持续循环
        let message = tokio::time::timeout_at(deadline, receiver.next()) // 绑定变量 message
            .await // 等待异步操作完成
            .map_err(|_| "idle timeout".to_string())? // 错误处理与转换
            .ok_or_else(|| "socket closed".to_string())? // 错误处理与转换
            .map_err(|_| "websocket error".to_string())?; // 错误处理与转换
        match message { // 模式匹配分支
            Message::Text(text) => { // 匹配分支处理
                if text.len() > MAX_WS_MESSAGE { // 条件判断
                    return Err("message too large".into()); // 返回结果
                } // 结束代码块
                return serde_json::from_str(text.as_str()) // 返回结果
                    .map_err(|_| "invalid relay message".into()); // 错误处理与转换
            } // 结束代码块
            Message::Binary(data) => { // 匹配分支处理
                if data.len() > MAX_WS_MESSAGE { // 条件判断
                    return Err("message too large".into()); // 返回结果
                } // 结束代码块
                return serde_json::from_slice(&data).map_err(|_| "invalid relay message".into()); // 返回结果
            } // 结束代码块
            Message::Ping(_) | Message::Pong(_) => continue, // 匹配分支处理
            Message::Close(_) => return Err("closed".into()), // 匹配分支处理
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

enum PeerInput { // 定义枚举 PeerInput
    Json(RelayClientMessage), // 调用 Json
    Payload(Bytes), // 调用 Payload
} // 结束代码块

async fn next_peer_message( // 定义异步函数 next_peer_message
    receiver: &mut futures_util::stream::SplitStream<WebSocket>, // 字段/参数 receiver
    timeout: Duration, // 字段/参数 timeout
) -> Result<PeerInput, String> { // 执行语句
    let deadline = tokio::time::Instant::now() + timeout; // 绑定变量 deadline
    loop { // 持续循环
        let message = tokio::time::timeout_at(deadline, receiver.next()) // 绑定变量 message
            .await // 等待异步操作完成
            .map_err(|_| "idle timeout".to_string())? // 错误处理与转换
            .ok_or_else(|| "socket closed".to_string())? // 错误处理与转换
            .map_err(|_| "websocket error".to_string())?; // 错误处理与转换
        match message { // 模式匹配分支
            Message::Text(text) => { // 匹配分支处理
                if text.len() > MAX_WS_MESSAGE { // 条件判断
                    return Err("message too large".into()); // 返回结果
                } // 结束代码块
                return serde_json::from_str(text.as_str()) // 返回结果
                    .map(PeerInput::Json) // 映射转换值
                    .map_err(|_| "invalid relay message".into()); // 错误处理与转换
            } // 结束代码块
            Message::Binary(data) => { // 匹配分支处理
                if data.len() > MAX_PAYLOAD_BYTES { // 条件判断
                    return Err("payload too large".into()); // 返回结果
                } // 结束代码块
                return Ok(PeerInput::Payload(data)); // 返回结果
            } // 结束代码块
            Message::Ping(_) | Message::Pong(_) => continue, // 匹配分支处理
            Message::Close(_) => return Err("closed".into()), // 匹配分支处理
        } // 结束代码块
    } // 结束代码块
} // 结束代码块
