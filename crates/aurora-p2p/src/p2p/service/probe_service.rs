//! P2P 连通性探测服务（对应 Java 工程中的 service 业务层）。

use std::{net::SocketAddr, time::Duration}; // 引入模块 std::

use crate::proto::Role; // 引入模块 crate::proto::Role

use crate::p2p::transport::RendezvousClient; // 引入模块 crate::p2p::transport::RendezvousClient

pub async fn run( // 定义公开异步函数 run
    server: SocketAddr, // 字段/参数 server
    code: String, // 字段/参数 code
    role: Role, // 字段/参数 role
    timeout: Duration, // 字段/参数 timeout
) -> Result<(), String> { // 执行语句
    let client = RendezvousClient::bind(server) // 绑定变量 client
        .await // 等待异步操作完成
        .map_err(|error| error.to_string())?; // 错误处理与转换
    let peer = client // 绑定变量 peer
        .rendezvous(&code, role, timeout) // 调用方法 rendezvous
        .await // 等待异步操作完成
        .map_err(|error| error.to_string())?; // 错误处理与转换
    println!( // 输出控制台信息
        "local={} observed={} peer={}", // 执行语句
        peer.local, peer.observed, peer.peer // 执行语句
    ); // 执行语句
    client // 执行语句
        .punch(peer.peer) // 调用方法 punch
        .await // 等待异步操作完成
        .map_err(|error| error.to_string())?; // 错误处理与转换
    let source = client // 绑定变量 source
        .wait_punch(timeout) // 调用方法 wait_punch
        .await // 等待异步操作完成
        .map_err(|error| error.to_string())?; // 错误处理与转换
    println!("punch_ok source={source}"); // 输出控制台信息
    Ok(()) // 返回成功结果
} // 结束代码块
