// 服务端端到端集成测试（通过 include! 挂入 main.rs）。
mod tests { // 声明子模块 tests
    use super::*; // 引入模块 super::*
    use futures_util::{SinkExt, StreamExt}; // 引入模块 futures_util::
    use tokio_tungstenite::{connect_async, tungstenite::Message}; // 引入模块 tokio_tungstenite::

    #[test] // 单元测试用例标记
    fn default_bind_listens_on_all_interfaces() { // 定义函数 default_bind_listens_on_all_interfaces
        assert_eq!(default_bind(), "0.0.0.0:8765"); // 断言校验结果
        assert_eq!(bind_is_loopback(&default_bind()), Some(false)); // 断言校验结果
        assert_eq!(bind_is_loopback("127.0.0.1:18765"), Some(true)); // 断言校验结果
        assert_eq!(bind_is_loopback("[::1]:8765"), Some(true)); // 断言校验结果
        assert_eq!(bind_is_loopback("0.0.0.0:8765"), Some(false)); // 断言校验结果
        assert_eq!(bind_is_loopback("192.168.1.10:8765"), Some(false)); // 断言校验结果
        assert_eq!(bind_is_loopback("localhost:8765"), None); // 断言校验结果
    } // 结束代码块

    #[tokio::test] // 异步单元测试标记
    async fn create_join_and_room_limits() { // 定义异步函数 create_join_and_room_limits
        let state = AppState::new(2); // 绑定变量 state
        let (host_tx, mut host_rx) = mpsc::channel(8); // 解构绑定变量
        let (ctrl_tx, _ctrl_rx) = mpsc::channel(8); // 解构绑定变量
        let ip = "127.0.0.1".parse().unwrap(); // 绑定变量 ip
        let (host, _) = create_room(&state, "123456789", &host_tx, ip).unwrap(); // 解构绑定变量
        assert_eq!(host, "123456789"); // 断言校验结果
        assert!(matches!( // 断言校验结果
            create_room(&state, "123456789", &host_tx, ip), // 调用 create_room
            Err(RelayError::Conflict) // 返回错误结果
        )); // 执行语句
        let (code, peer) = join_room(&state, "123456789", &ctrl_tx, ip).unwrap(); // 解构绑定变量
        assert_eq!(code, "123456789"); // 断言校验结果
        assert_eq!(peer.id, 2); // 断言校验结果
        notify_host_joined(&state, &code, peer.id).await; // 调用 notify_host_joined
        assert!(matches!( // 断言校验结果
            host_rx.recv().await.unwrap(), // 执行语句
            PeerOutbound::Json(RelayServerMessage::PeerJoined) // 执行语句
        )); // 执行语句
        assert!(matches!( // 断言校验结果
            join_room(&state, "123456789", &ctrl_tx, ip), // 调用 join_room
            Err(RelayError::RoomFull) // 返回错误结果
        )); // 执行语句
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn repeated_join_attempts_are_rate_limited_per_room() { // 定义函数 repeated_join_attempts_are_rate_limited_per_room
        let state = AppState::new(2); // 绑定变量 state
        let (host_tx, _host_rx) = mpsc::channel(16); // 解构绑定变量
        let (ctrl_tx, _ctrl_rx) = mpsc::channel(8); // 解构绑定变量
        let ip = "127.0.0.1".parse().unwrap(); // 绑定变量 ip
        create_room(&state, "123456789", &host_tx, ip).unwrap(); // 调用 create_room
        for _ in 0..JOIN_ATTEMPTS_LIMIT { // 遍历循环
            let (_, peer) = join_room(&state, "123456789", &ctrl_tx, ip).unwrap(); // 解构绑定变量
            leave_room(&state, "123456789", Role::Controller, peer.id); // 调用 leave_room
        } // 结束代码块
        assert!(matches!( // 断言校验结果
            join_room(&state, "123456789", &ctrl_tx, ip), // 调用 join_room
            Err(RelayError::RateLimited) // 返回错误结果
        )); // 执行语句
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn join_attempts_are_rate_limited_per_source_ip_across_rooms() { // 定义函数 join_attempts_are_rate_limited_per_source_ip_across_rooms
        let state = AppState::new(4); // 绑定变量 state
        let (tx, _rx) = mpsc::channel(8); // 解构绑定变量
        let attacker: IpAddr = "203.0.113.9".parse().unwrap(); // 绑定变量 attacker
        for _ in 0..IP_JOIN_LIMIT { // 遍历循环
            assert!(matches!( // 断言校验结果
                join_room(&state, "123456789", &tx, attacker), // 调用 join_room
                Err(RelayError::RoomMissing) // 返回错误结果
            )); // 执行语句
        } // 结束代码块
        assert!(matches!( // 断言校验结果
            join_room(&state, "123456789", &tx, attacker), // 调用 join_room
            Err(RelayError::RateLimited) // 返回错误结果
        )); // 执行语句
        let other: IpAddr = "198.51.100.7".parse().unwrap(); // 绑定变量 other
        assert!(matches!( // 断言校验结果
            join_room(&state, "123456789", &tx, other), // 调用 join_room
            Err(RelayError::RoomMissing) // 返回错误结果
        )); // 执行语句
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn active_room_quota_is_enforced_per_source_ip() { // 定义函数 active_room_quota_is_enforced_per_source_ip
        let state = AppState::new(64); // 绑定变量 state
        let (tx, _rx) = mpsc::channel(8); // 解构绑定变量
        let ip: IpAddr = "203.0.113.10".parse().unwrap(); // 绑定变量 ip
        let mut peers = Vec::new(); // 声明可变变量 peers
        for index in 0..IP_ACTIVE_ROOMS_LIMIT { // 遍历循环
            let digit = (b'2' + index as u8) as char; // 绑定变量 digit
            let code = format!("1234567{digit}{digit}"); // 绑定变量 code
            let (_, peer) = create_room(&state, &code, &tx, ip).unwrap(); // 解构绑定变量
            peers.push((code, peer)); // 执行语句
        } // 结束代码块
        assert!(matches!( // 断言校验结果
            create_room(&state, "123456792", &tx, ip), // 调用 create_room
            Err(RelayError::RateLimited) // 返回错误结果
        )); // 执行语句
        let (code, peer) = peers.pop().unwrap(); // 解构绑定变量
        leave_room(&state, &code, Role::Host, peer.id); // 调用 leave_room
        assert!(create_room(&state, "123456792", &tx, ip).is_ok()); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn create_attempt_window_is_enforced_per_source_ip() { // 定义函数 create_attempt_window_is_enforced_per_source_ip
        let state = AppState::new(64); // 绑定变量 state
        let (tx, _rx) = mpsc::channel(8); // 解构绑定变量
        let ip: IpAddr = "203.0.113.11".parse().unwrap(); // 绑定变量 ip
        for index in 0..IP_CREATE_LIMIT { // 遍历循环
            let d1 = (index / 10) % 10; let d2 = index % 10; // 绑定变量 d1
            let code = format!("12{d1}{d2}56722"); // 绑定变量 code
            let (_, peer) = create_room(&state, &code, &tx, ip).unwrap(); // 解构绑定变量
            leave_room(&state, &code, Role::Host, peer.id); // 调用 leave_room
        } // 结束代码块
        assert!(matches!( // 断言校验结果
            create_room(&state, "123456792", &tx, ip), // 调用 create_room
            Err(RelayError::RateLimited) // 返回错误结果
        )); // 执行语句
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn forwarded_for_is_ignored_unless_proxy_is_trusted() { // 定义函数 forwarded_for_is_ignored_unless_proxy_is_trusted
        use axum::http::{HeaderName, HeaderValue}; // 引入模块 axum::http::
        let peer: IpAddr = "127.0.0.1".parse().unwrap(); // 绑定变量 peer
        let headers: HeaderMap = [( // 绑定变量 headers
            HeaderName::from_static("x-forwarded-for"), // 执行语句
            HeaderValue::from_static("203.0.113.5, 10.0.0.2"), // 执行语句
        )] // 执行语句
        .into_iter() // 调用方法 into_iter
        .collect(); // 收集为集合
        assert_eq!(resolve_client_ip(peer, &headers, false), peer); // 断言校验结果
        assert_eq!( // 断言校验结果
            resolve_client_ip(peer, &headers, true), // 调用 resolve_client_ip
            "10.0.0.2".parse::<IpAddr>().unwrap() // 执行语句
        ); // 执行语句
        let real_ip: HeaderMap = [( // 绑定变量 real_ip
            HeaderName::from_static("x-real-ip"), // 执行语句
            HeaderValue::from_static("198.51.100.8"), // 执行语句
        )] // 执行语句
        .into_iter() // 调用方法 into_iter
        .collect(); // 收集为集合
        assert_eq!( // 断言校验结果
            resolve_client_ip(peer, &real_ip, true), // 调用 resolve_client_ip
            "198.51.100.8".parse::<IpAddr>().unwrap() // 执行语句
        ); // 执行语句
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn invalid_codes_are_rejected() { // 定义函数 invalid_codes_are_rejected
        let state = AppState::new(1); // 绑定变量 state
        let (tx, _rx) = mpsc::channel(1); // 解构绑定变量
        assert!(matches!( // 断言校验结果
            create_room(&state, "ABC", &tx, "127.0.0.1".parse().unwrap()), // 调用 create_room
            Err(RelayError::InvalidCode) // 返回错误结果
        )); // 执行语句
    } // 结束代码块

    async fn send_client( // 定义异步函数 send_client
        socket: &mut tokio_tungstenite::WebSocketStream< // 字段/参数 socket
            tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>, // 字段/参数 tokio_tungstenite
        >, // 执行语句
        message: RelayClientMessage, // 字段/参数 message
    ) { // 执行语句
        socket // 执行语句
            .send(Message::text(serde_json::to_string(&message).unwrap())) // 调用方法 send
            .await // 等待异步操作完成
            .unwrap(); // 提取结果值
    } // 结束代码块

    async fn recv_client( // 定义异步函数 recv_client
        socket: &mut tokio_tungstenite::WebSocketStream< // 字段/参数 socket
            tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>, // 字段/参数 tokio_tungstenite
        >, // 执行语句
    ) -> RelayServerMessage { // 执行语句
        loop { // 持续循环
            let message = tokio::time::timeout(Duration::from_secs(3), socket.next()) // 绑定变量 message
                .await // 等待异步操作完成
                .expect("relay response timeout") // 提取结果值
                .expect("socket closed") // 提取结果值
                .expect("websocket error"); // 提取结果值
            if let Message::Text(text) = message { // 模式匹配条件分支
                return serde_json::from_str(text.as_str()).unwrap(); // 返回结果
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块

    async fn expect_no_message( // 定义异步函数 expect_no_message
        socket: &mut tokio_tungstenite::WebSocketStream< // 字段/参数 socket
            tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>, // 字段/参数 tokio_tungstenite
        >, // 执行语句
        window: Duration, // 字段/参数 window
    ) { // 执行语句
        if let Ok(Some(Ok(message))) = tokio::time::timeout(window, socket.next()).await { // 模式匹配条件分支
            panic!("unexpected relay message: {message:?}"); // 异常终止或未实现分支
        } // 结束代码块
    } // 结束代码块

    #[tokio::test] // 异步单元测试标记
    async fn shared_room_routes_each_controller_to_its_own_host_slot() { // 定义异步函数 shared_room_routes_each_controller_to_its_own_host_slot
        let state = AppState::new(4); // 绑定变量 state
        let ip = "127.0.0.1".parse().unwrap(); // 绑定变量 ip
        let token = [7; 32]; // 绑定变量 token
        let code = "123456789"; // 绑定变量 code
        let (tx, _room_rx) = mpsc::channel(8); // 解构绑定变量
        let (_, supervisor) = create_room_inner(&state, code, &tx, ip, Some(token)).unwrap(); // 解构绑定变量
        assert!(matches!( // 断言校验结果
            attach_host(&state, code, &tx, ip, &[9; 32], 0), // 调用 attach_host
            Err(RelayError::Unauthorized) // 返回错误结果
        )); // 执行语句
        let mut peers = Vec::new(); // 声明可变变量 peers
        let mut sockets = Vec::new(); // 声明可变变量 sockets
        for index in 0..aurora_proto::proto::MAX_ROOM_CLIENTS { // 遍历循环
            let (host_tx, mut host_rx) = mpsc::channel(4); // 解构绑定变量
            let (_, host) = attach_host(&state, code, &host_tx, ip, &token, index).unwrap(); // 解构绑定变量
            assert!(matches!( // 断言校验结果
                host_rx.recv().await, // 执行语句
                Some(PeerOutbound::Json(RelayServerMessage::Created { .. })) // 构造有值选项
            )); // 执行语句
            let (client_tx, client_rx) = mpsc::channel(4); // 解构绑定变量
            let (_, client) = join_room(&state, code, &client_tx, ip).unwrap(); // 解构绑定变量
            notify_host_joined(&state, code, client.id).await; // 调用 notify_host_joined
            assert!(matches!( // 断言校验结果
                host_rx.recv().await, // 执行语句
                Some(PeerOutbound::Json(RelayServerMessage::PeerJoined)) // 构造有值选项
            )); // 执行语句
            peers.push((host, client)); // 执行语句
            sockets.push((host_rx, client_rx)); // 执行语句
        } // 结束代码块
        assert!(matches!( // 断言校验结果
            join_room(&state, code, &tx, ip), // 调用 join_room
            Err(RelayError::RoomFull) // 返回错误结果
        )); // 执行语句
        let payload = Bytes::from_static(b"encrypted payload"); // 绑定变量 payload
        forward_to_peer( // 调用 forward_to_peer
            &state, // 执行语句
            code, // 传入或列举 code
            peers[1].0.id, // 执行语句
            Role::Host, // 执行语句
            PeerOutbound::Payload(payload.clone()), // 执行语句
        ) // 结束代码块
        .await // 等待异步操作完成
        .unwrap(); // 提取结果值
        assert!( // 断言校验结果
            matches!(sockets[1].1.recv().await, Some(PeerOutbound::Payload(data)) if data == payload) // 执行语句
        ); // 执行语句
        assert!(matches!( // 断言校验结果
            sockets[0].1.try_recv(), // 执行语句
            Err(mpsc::error::TryRecvError::Empty) // 返回错误结果
        )); // 执行语句

        leave_room(&state, code, Role::Controller, peers[0].1.id); // 调用 leave_room
        assert!(matches!( // 断言校验结果
            sockets[0].0.recv().await, // 执行语句
            Some(PeerOutbound::Json(RelayServerMessage::PeerLeft)) // 构造有值选项
        )); // 执行语句
        assert!(peer_is_present( // 断言校验结果
            &state, // 执行语句
            code, // 传入或列举 code
            Role::Controller, // 执行语句
            peers[1].1.id // 执行语句
        )); // 执行语句
        assert!(target_peer(&state, code, Role::Host, peers[0].0.id).is_none()); // 断言校验结果
        let (new_tx, _new_rx) = mpsc::channel(4); // 解构绑定变量
        let (_, new_host) = attach_host(&state, code, &new_tx, ip, &token, 0).unwrap(); // 解构绑定变量
        let (_, new_client) = join_room(&state, code, &tx, ip).unwrap(); // 解构绑定变量
        assert_eq!( // 断言校验结果
            target_peer(&state, code, Role::Controller, new_client.id) // 调用 target_peer
                .unwrap() // 提取结果值
                .id, // 调用方法 id
            new_host.id // 执行语句
        ); // 执行语句
        leave_room(&state, code, Role::Host, supervisor.id); // 调用 leave_room
        assert!(matches!( // 断言校验结果
            sockets[1].1.recv().await, // 执行语句
            Some(PeerOutbound::Json(RelayServerMessage::PeerLeft)) // 构造有值选项
        )); // 执行语句
    } // 结束代码块

    #[tokio::test] // 异步单元测试标记
    async fn websocket_room_lifecycle_and_payload_forwarding() { // 定义异步函数 websocket_room_lifecycle_and_payload_forwarding
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap(); // 绑定变量 listener
        let addr = listener.local_addr().unwrap(); // 绑定变量 addr
        let state = AppState::new(4); // 绑定变量 state
        let app = router(state); // 绑定变量 app
        let server = tokio::spawn(async move { // 绑定变量 server
            axum::serve( // 字段/参数 axum
                listener, // 传入或列举 listener
                app.into_make_service_with_connect_info::<SocketAddr>(), // 执行语句
            ) // 结束代码块
            .await // 等待异步操作完成
            .unwrap(); // 提取结果值
        }); // 结束代码块
        let url = format!("ws://{addr}/ws"); // 绑定变量 url

        let (mut host, _) = connect_async(&url).await.unwrap(); // 解构绑定变量
        send_client( // 调用 send_client
            &mut host, // 执行语句
            RelayClientMessage::Create { // 执行语句
                code: "123456789".into(), // 字段/参数 code
            }, // 结束代码块
        ) // 结束代码块
        .await; // 等待异步操作完成
        assert!(matches!( // 断言校验结果
            recv_client(&mut host).await, // 调用 recv_client
            RelayServerMessage::Created { code, .. } if code == "123456789" // 执行语句
        )); // 执行语句
        expect_no_message(&mut host, Duration::from_millis(120)).await; // 调用 expect_no_message

        let (mut controller, _) = connect_async(&url).await.unwrap(); // 解构绑定变量
        send_client( // 调用 send_client
            &mut controller, // 执行语句
            RelayClientMessage::Join { // 执行语句
                code: "123 456 789".into(), // 字段/参数 code
            }, // 结束代码块
        ) // 结束代码块
        .await; // 等待异步操作完成
        assert!(matches!( // 断言校验结果
            recv_client(&mut controller).await, // 调用 recv_client
            RelayServerMessage::Joined { code } if code == "123456789" // 执行语句
        )); // 执行语句
        expect_no_message(&mut controller, Duration::from_millis(120)).await; // 调用 expect_no_message
        assert_eq!(recv_client(&mut host).await, RelayServerMessage::PeerJoined); // 断言校验结果
        expect_no_message(&mut host, Duration::from_millis(120)).await; // 调用 expect_no_message

        send_client( // 调用 send_client
            &mut controller, // 执行语句
            RelayClientMessage::Payload { // 执行语句
                data: vec![1, 2, 3, 4], // 字段/参数 data
            }, // 结束代码块
        ) // 结束代码块
        .await; // 等待异步操作完成
        assert_eq!( // 断言校验结果
            recv_client(&mut host).await, // 调用 recv_client
            RelayServerMessage::Payload { // 执行语句
                data: vec![1, 2, 3, 4] // 字段/参数 data
            } // 结束代码块
        ); // 执行语句
        send_client( // 调用 send_client
            &mut host, // 执行语句
            RelayClientMessage::Payload { // 执行语句
                data: vec![9, 8, 7], // 字段/参数 data
            }, // 结束代码块
        ) // 结束代码块
        .await; // 等待异步操作完成
        assert_eq!( // 断言校验结果
            recv_client(&mut controller).await, // 调用 recv_client
            RelayServerMessage::Payload { // 执行语句
                data: vec![9, 8, 7] // 字段/参数 data
            } // 结束代码块
        ); // 执行语句

        server.abort(); // 执行语句
    } // 结束代码块

    #[tokio::test] // 异步单元测试标记
    async fn health_reports_optional_p2p_rendezvous() { // 定义异步函数 health_reports_optional_p2p_rendezvous
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap(); // 绑定变量 listener
        let addr = listener.local_addr().unwrap(); // 绑定变量 addr
        let p2p = RendezvousServer::bind( // 绑定变量 p2p
            "127.0.0.1:0".parse().unwrap(), // 执行语句
            ServerConfig { // 构造或分支 ServerConfig
                max_rooms: 7, // 字段/参数 max_rooms
                ..ServerConfig::default() // 链式调用
            }, // 结束代码块
        ) // 结束代码块
        .await // 等待异步操作完成
        .unwrap(); // 提取结果值
        let app = router(AppState::with_p2p(4, Some(p2p))); // 绑定变量 app
        let server = tokio::spawn(async move { // 绑定变量 server
            axum::serve( // 字段/参数 axum
                listener, // 传入或列举 listener
                app.into_make_service_with_connect_info::<SocketAddr>(), // 执行语句
            ) // 结束代码块
            .await // 等待异步操作完成
            .unwrap(); // 提取结果值
        }); // 结束代码块

        let body: serde_json::Value = reqwest::get(format!("http://{addr}/health")) // 绑定变量 body
            .await // 等待异步操作完成
            .unwrap() // 提取结果值
            .json() // 调用方法 json
            .await // 等待异步操作完成
            .unwrap(); // 提取结果值
        assert_eq!(body["service"], "aurora-server"); // 断言校验结果
        assert_eq!(body["p2p"]["enabled"], true); // 断言校验结果
        assert_eq!(body["p2p"]["max_rooms"], 7); // 断言校验结果
        assert_eq!(body["p2p"]["rooms"], 0); // 断言校验结果
        server.abort(); // 执行语句
    } // 结束代码块

    #[tokio::test] // 异步单元测试标记
    async fn websocket_rejects_missing_room_and_third_participant() { // 定义异步函数 websocket_rejects_missing_room_and_third_participant
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap(); // 绑定变量 listener
        let addr = listener.local_addr().unwrap(); // 绑定变量 addr
        let app = router(AppState::new(4)); // 绑定变量 app
        let server = tokio::spawn(async move { // 绑定变量 server
            axum::serve( // 字段/参数 axum
                listener, // 传入或列举 listener
                app.into_make_service_with_connect_info::<SocketAddr>(), // 执行语句
            ) // 结束代码块
            .await // 等待异步操作完成
            .unwrap(); // 提取结果值
        }); // 结束代码块
        let url = format!("ws://{addr}/ws"); // 绑定变量 url

        let (mut missing, _) = connect_async(&url).await.unwrap(); // 解构绑定变量
        send_client( // 调用 send_client
            &mut missing, // 执行语句
            RelayClientMessage::Join { // 执行语句
                code: "123456789".into(), // 字段/参数 code
            }, // 结束代码块
        ) // 结束代码块
        .await; // 等待异步操作完成
        assert_eq!( // 断言校验结果
            recv_client(&mut missing).await, // 调用 recv_client
            RelayServerMessage::Error { // 执行语句
                error: RelayError::RoomMissing // 字段/参数 error
            } // 结束代码块
        ); // 执行语句

        let (mut host, _) = connect_async(&url).await.unwrap(); // 解构绑定变量
        send_client( // 调用 send_client
            &mut host, // 执行语句
            RelayClientMessage::Create { // 执行语句
                code: "123456789".into(), // 字段/参数 code
            }, // 结束代码块
        ) // 结束代码块
        .await; // 等待异步操作完成
        let _ = recv_client(&mut host).await; // 绑定变量 _
        let (mut controller, _) = connect_async(&url).await.unwrap(); // 解构绑定变量
        send_client( // 调用 send_client
            &mut controller, // 执行语句
            RelayClientMessage::Join { // 执行语句
                code: "123456789".into(), // 字段/参数 code
            }, // 结束代码块
        ) // 结束代码块
        .await; // 等待异步操作完成
        let _ = recv_client(&mut controller).await; // 绑定变量 _
        let (mut third, _) = connect_async(&url).await.unwrap(); // 解构绑定变量
        send_client( // 调用 send_client
            &mut third, // 执行语句
            RelayClientMessage::Join { // 执行语句
                code: "123456789".into(), // 字段/参数 code
            }, // 结束代码块
        ) // 结束代码块
        .await; // 等待异步操作完成
        assert_eq!( // 断言校验结果
            recv_client(&mut third).await, // 调用 recv_client
            RelayServerMessage::Error { // 执行语句
                error: RelayError::RoomFull // 字段/参数 error
            } // 结束代码块
        ); // 执行语句
        server.abort(); // 执行语句
    } // 结束代码块

    #[tokio::test] // 异步单元测试标记
    async fn sustained_frame_chunks_are_not_rate_limited() { // 定义异步函数 sustained_frame_chunks_are_not_rate_limited
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap(); // 绑定变量 listener
        let addr = listener.local_addr().unwrap(); // 绑定变量 addr
        let app = router(AppState::new(4)); // 绑定变量 app
        let server = tokio::spawn(async move { // 绑定变量 server
            axum::serve( // 字段/参数 axum
                listener, // 传入或列举 listener
                app.into_make_service_with_connect_info::<SocketAddr>(), // 执行语句
            ) // 结束代码块
            .await // 等待异步操作完成
            .unwrap(); // 提取结果值
        }); // 结束代码块
        let url = format!("ws://{addr}/ws"); // 绑定变量 url

        let (mut host, _) = connect_async(&url).await.unwrap(); // 解构绑定变量
        send_client( // 调用 send_client
            &mut host, // 执行语句
            RelayClientMessage::Create { // 执行语句
                code: "123456789".into(), // 字段/参数 code
            }, // 结束代码块
        ) // 结束代码块
        .await; // 等待异步操作完成
        assert!(matches!( // 断言校验结果
            recv_client(&mut host).await, // 调用 recv_client
            RelayServerMessage::Created { .. } // 执行语句
        )); // 执行语句

        let (mut controller, _) = connect_async(&url).await.unwrap(); // 解构绑定变量
        send_client( // 调用 send_client
            &mut controller, // 执行语句
            RelayClientMessage::Join { // 执行语句
                code: "123456789".into(), // 字段/参数 code
            }, // 结束代码块
        ) // 结束代码块
        .await; // 等待异步操作完成
        assert!(matches!( // 断言校验结果
            recv_client(&mut controller).await, // 调用 recv_client
            RelayServerMessage::Joined { .. } // 执行语句
        )); // 执行语句
        assert_eq!(recv_client(&mut host).await, RelayServerMessage::PeerJoined); // 断言校验结果

        let chunk = vec![7_u8; 50 * 1024]; // 绑定变量 chunk
        let chunk_len = chunk.len(); // 绑定变量 chunk_len
        let observer = tokio::spawn(async move { // 绑定变量 observer
            for _ in 0..120 { // 遍历循环
                assert!(matches!( // 断言校验结果
                    recv_client(&mut host).await, // 调用 recv_client
                    RelayServerMessage::Payload { data } if data.len() == chunk_len // 执行语句
                )); // 执行语句
            } // 结束代码块
        }); // 结束代码块
        for _ in 0..120 { // 遍历循环
            send_client( // 调用 send_client
                &mut controller, // 执行语句
                RelayClientMessage::Payload { // 执行语句
                    data: chunk.clone(), // 字段/参数 data
                }, // 结束代码块
            ) // 结束代码块
            .await; // 等待异步操作完成
        } // 结束代码块
        observer.await.unwrap(); // 执行语句

        server.abort(); // 执行语句
    } // 结束代码块

    #[tokio::test] // 异步单元测试标记
    async fn slow_peer_backpressures_instead_of_dropping_frame_chunks() { // 定义异步函数 slow_peer_backpressures_instead_of_dropping_frame_chunks
        let state = AppState::new(2); // 绑定变量 state
        let ip = "127.0.0.1".parse().unwrap(); // 绑定变量 ip
        let (host_tx, _host_rx) = mpsc::channel(8); // 解构绑定变量
        let (controller_tx, mut controller_rx) = mpsc::channel(1); // 解构绑定变量
        let (code, host) = create_room(&state, "123-456-789", &host_tx, ip).unwrap(); // 解构绑定变量
        let (_, _controller) = join_room(&state, "123-456-789", &controller_tx, ip).unwrap(); // 解构绑定变量

        let producer = tokio::spawn(async move { // 绑定变量 producer
            for marker in 0_u8..3 { // 遍历循环
                forward_to_peer( // 调用 forward_to_peer
                    &state, // 执行语句
                    &code, // 执行语句
                    host.id, // 执行语句
                    Role::Host, // 执行语句
                    PeerOutbound::Payload(Bytes::from(vec![marker; 50 * 1024])), // 执行语句
                ) // 结束代码块
                .await // 等待异步操作完成
                .unwrap(); // 提取结果值
            } // 结束代码块
        }); // 结束代码块
        tokio::time::sleep(Duration::from_millis(50)).await; // 字段/参数 tokio
        assert!( // 断言校验结果
            !producer.is_finished(), // 执行语句
            "relay must wait for queue space instead of dropping a chunk" // 执行语句
        ); // 执行语句

        for marker in 0_u8..3 { // 遍历循环
            let message = tokio::time::timeout(Duration::from_secs(2), controller_rx.recv()) // 绑定变量 message
                .await // 等待异步操作完成
                .expect("slow peer should eventually receive every chunk") // 提取结果值
                .expect("controller queue closed"); // 提取结果值
            let PeerOutbound::Payload(data) = message else { // 绑定变量 PeerOutbound
                panic!("expected a forwarded video payload"); // 异常终止或未实现分支
            }; // 结束代码块
            assert_eq!(data.len(), 50 * 1024); // 断言校验结果
            assert!( // 断言校验结果
                data.iter().all(|byte| *byte == marker), // 执行语句
                "chunks arrived out of order or one was dropped" // 执行语句
            ); // 执行语句
        } // 结束代码块
        producer.await.unwrap(); // 执行语句
    } // 结束代码块

    async fn spawn_http_server(state: AppState) -> (SocketAddr, tokio::task::JoinHandle<()>) { // 定义异步函数 spawn_http_server
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap(); // 绑定变量 listener
        let addr = listener.local_addr().unwrap(); // 绑定变量 addr
        let app = router(state); // 绑定变量 app
        let server = tokio::spawn(async move { // 绑定变量 server
            axum::serve( // 字段/参数 axum
                listener, // 传入或列举 listener
                app.into_make_service_with_connect_info::<SocketAddr>(), // 执行语句
            ) // 结束代码块
            .await // 等待异步操作完成
            .unwrap(); // 提取结果值
        }); // 结束代码块
        (addr, server) // 执行语句
    } // 结束代码块

    #[tokio::test] // 异步单元测试标记
    async fn web_console_and_browser_assets_are_served_same_origin() { // 定义异步函数 web_console_and_browser_assets_are_served_same_origin
        let (addr, server) = spawn_http_server(AppState::new(4)).await; // 解构绑定变量

        for path in ["/", "/admin", "/app"] { // 遍历循环
            let response = reqwest::get(format!("http://{addr}{path}")).await.unwrap(); // 绑定变量 response
            assert_eq!(response.status(), StatusCode::OK); // 断言校验结果
            let headers = response.headers(); // 绑定变量 headers
            assert_eq!( // 断言校验结果
                headers // 执行语句
                    .get("x-frame-options") // 调用方法 get
                    .and_then(|value| value.to_str().ok()), // 映射转换值
                Some("DENY") // 构造有值选项
            ); // 执行语句
            assert_eq!( // 断言校验结果
                headers // 执行语句
                    .get(header::X_CONTENT_TYPE_OPTIONS) // 调用方法 get
                    .and_then(|value| value.to_str().ok()), // 映射转换值
                Some("nosniff") // 构造有值选项
            ); // 执行语句
            assert!(headers // 断言校验结果
                .get("content-security-policy") // 调用方法 get
                .and_then(|value| value.to_str().ok()) // 映射转换值
                .unwrap_or_default() // 调用方法 unwrap_or_default
                .contains("frame-ancestors 'none'")); // 调用方法 contains
            assert_eq!( // 断言校验结果
                headers // 执行语句
                    .get(header::CACHE_CONTROL) // 调用方法 get
                    .and_then(|value| value.to_str().ok()), // 映射转换值
                Some("no-store") // 构造有值选项
            ); // 执行语句
            assert!(response // 断言校验结果
                .headers() // 调用方法 headers
                .get(header::CONTENT_TYPE) // 调用方法 get
                .and_then(|value| value.to_str().ok()) // 映射转换值
                .unwrap_or_default() // 调用方法 unwrap_or_default
                .starts_with("text/html")); // 调用方法 starts_with
            let body = response.text().await.unwrap(); // 绑定变量 body
            assert!(body.contains("Aurora Desk")); // 断言校验结果
            if path == "/app" { // 条件判断
                assert!(body.contains("Firefox")); // 断言校验结果
                assert!(body.contains("Safari 未实机")); // 断言校验结果
            } // 结束代码块
        } // 结束代码块

        let css = reqwest::get(format!("http://{addr}/assets/app.css")) // 绑定变量 css
            .await // 等待异步操作完成
            .unwrap(); // 提取结果值
        assert!(css // 断言校验结果
            .headers() // 调用方法 headers
            .get(header::CONTENT_TYPE) // 调用方法 get
            .and_then(|value| value.to_str().ok()) // 映射转换值
            .unwrap_or_default() // 调用方法 unwrap_or_default
            .starts_with("text/css")); // 调用方法 starts_with
        let css = css.text().await.unwrap(); // 绑定变量 css
        assert!(!css.contains("@import")); // 断言校验结果
        assert!(css.contains("[hidden]")); // 断言校验结果
        assert!(css.contains("display: none !important")); // 断言校验结果

        let js = reqwest::get(format!("http://{addr}/assets/app.js")) // 绑定变量 js
            .await // 等待异步操作完成
            .unwrap(); // 提取结果值
        assert!(js // 断言校验结果
            .headers() // 调用方法 headers
            .get(header::CONTENT_TYPE) // 调用方法 get
            .and_then(|value| value.to_str().ok()) // 映射转换值
            .unwrap_or_default() // 调用方法 unwrap_or_default
            .starts_with("application/javascript")); // 调用方法 starts_with
        let js = js.text().await.unwrap(); // 绑定变量 js
        assert!(js.contains("aurora_core.wasm")); // 断言校验结果
        assert!(js.contains("textContent") || js.contains("textContent")); // 断言校验结果
        assert!(!js.contains("innerHTML")); // 断言校验结果
        assert!(js.contains("expectedCode")); // 断言校验结果
        assert!(js.contains("session_code")); // 断言校验结果

        let admin_js = reqwest::get(format!("http://{addr}/assets/admin.js")) // 绑定变量 admin_js
            .await // 等待异步操作完成
            .unwrap(); // 提取结果值
        assert!(admin_js // 断言校验结果
            .headers() // 调用方法 headers
            .get(header::CONTENT_TYPE) // 调用方法 get
            .and_then(|value| value.to_str().ok()) // 映射转换值
            .unwrap_or_default() // 调用方法 unwrap_or_default
            .starts_with("application/javascript")); // 调用方法 starts_with
        let admin_js = admin_js.text().await.unwrap(); // 绑定变量 admin_js
        assert!(admin_js.contains("/api/admin/session")); // 断言校验结果
        assert!(admin_js.contains("/api/admin/overview")); // 断言校验结果
        assert!(admin_js.contains("aurora.admin.handoff")); // 断言校验结果
        assert!(!admin_js.contains("innerHTML")); // 断言校验结果

        let wasm = reqwest::get(format!("http://{addr}/assets/aurora_core.wasm")) // 绑定变量 wasm
            .await // 等待异步操作完成
            .unwrap(); // 提取结果值
        assert_eq!( // 断言校验结果
            wasm.headers() // 执行语句
                .get(header::CONTENT_TYPE) // 调用方法 get
                .and_then(|value| value.to_str().ok()), // 映射转换值
            Some("application/wasm") // 构造有值选项
        ); // 执行语句
        let wasm = wasm.bytes().await.unwrap(); // 绑定变量 wasm
        assert!(wasm.len() > 100_000); // 断言校验结果
        assert_eq!(&wasm[..4], b"\0asm"); // 断言校验结果

        let missing = reqwest::get(format!("http://{addr}/assets/..%2Fsecret")) // 绑定变量 missing
            .await // 等待异步操作完成
            .unwrap(); // 提取结果值
        assert_eq!(missing.status(), StatusCode::NOT_FOUND); // 断言校验结果

        server.abort(); // 执行语句
    } // 结束代码块

    #[tokio::test] // 异步单元测试标记
    async fn pwa_manifest_service_worker_and_icons_are_served_same_origin() { // 定义异步函数 pwa_manifest_service_worker_and_icons_are_served_same_origin
        let (addr, server) = spawn_http_server(AppState::new(4)).await; // 解构绑定变量

        let manifest = reqwest::get(format!("http://{addr}/manifest.webmanifest")) // 绑定变量 manifest
            .await // 等待异步操作完成
            .unwrap(); // 提取结果值
        assert_eq!(manifest.status(), StatusCode::OK); // 断言校验结果
        assert!(manifest // 断言校验结果
            .headers() // 调用方法 headers
            .get(header::CONTENT_TYPE) // 调用方法 get
            .and_then(|value| value.to_str().ok()) // 映射转换值
            .unwrap_or_default() // 调用方法 unwrap_or_default
            .starts_with("application/manifest+json")); // 调用方法 starts_with
        let manifest: serde_json::Value = manifest.json().await.unwrap(); // 绑定变量 manifest
        assert_eq!(manifest["name"], "Aurora Desk"); // 断言校验结果
        assert_eq!(manifest["start_url"], "/app"); // 断言校验结果
        assert_eq!(manifest["display"], "standalone"); // 断言校验结果
        let icons = manifest["icons"].as_array().expect("icons is an array"); // 绑定变量 icons
        assert!(icons.len() >= 2); // 断言校验结果
        assert!(icons.iter().any(|entry| entry["purpose"] == "maskable")); // 断言校验结果

        let worker = reqwest::get(format!("http://{addr}/sw.js")).await.unwrap(); // 绑定变量 worker
        assert_eq!(worker.status(), StatusCode::OK); // 断言校验结果
        assert!(worker // 断言校验结果
            .headers() // 调用方法 headers
            .get(header::CONTENT_TYPE) // 调用方法 get
            .and_then(|value| value.to_str().ok()) // 映射转换值
            .unwrap_or_default() // 调用方法 unwrap_or_default
            .starts_with("text/javascript")); // 调用方法 starts_with
        let worker = worker.text().await.unwrap(); // 绑定变量 worker
        assert!(worker.contains("aurora-web-v2")); // 断言校验结果
        assert!(worker.contains("/app")); // 断言校验结果
        assert!(worker.contains("/assets/aurora_core.wasm")); // 断言校验结果

        for name in [ // 遍历循环
            "icon-192.png", // 执行语句
            "icon-512.png", // 执行语句
            "icon-maskable-512.png", // 执行语句
            "apple-touch-icon-180.png", // 执行语句
        ] { // 执行语句
            let response = reqwest::get(format!("http://{addr}/assets/icons/{name}")) // 绑定变量 response
                .await // 等待异步操作完成
                .unwrap(); // 提取结果值
            assert_eq!(response.status(), StatusCode::OK, "icon {name}"); // 断言校验结果
            assert_eq!( // 断言校验结果
                response // 执行语句
                    .headers() // 调用方法 headers
                    .get(header::CONTENT_TYPE) // 调用方法 get
                    .and_then(|value| value.to_str().ok()), // 映射转换值
                Some("image/png"), // 构造有值选项
                "content type for icon {name}", // 执行语句
            ); // 执行语句
            let bytes = response.bytes().await.unwrap(); // 绑定变量 bytes
            assert_eq!(&bytes[..4], b"\x89PNG", "PNG magic for icon {name}"); // 断言校验结果
        } // 结束代码块

        let unknown = reqwest::get(format!("http://{addr}/assets/icons/unknown.png")) // 绑定变量 unknown
            .await // 等待异步操作完成
            .unwrap(); // 提取结果值
        assert_eq!(unknown.status(), StatusCode::NOT_FOUND); // 断言校验结果

        let favicon = reqwest::get(format!("http://{addr}/favicon.ico")) // 绑定变量 favicon
            .await // 等待异步操作完成
            .unwrap(); // 提取结果值
        assert_eq!(favicon.status(), StatusCode::OK); // 断言校验结果
        assert_eq!( // 断言校验结果
            favicon // 执行语句
                .headers() // 调用方法 headers
                .get(header::CONTENT_TYPE) // 调用方法 get
                .and_then(|value| value.to_str().ok()), // 映射转换值
            Some("image/png"), // 构造有值选项
        ); // 执行语句

        let app = reqwest::get(format!("http://{addr}/app")).await.unwrap(); // 绑定变量 app
        let html = app.text().await.unwrap(); // 绑定变量 html
        assert!(html.contains("manifest.webmanifest")); // 断言校验结果
        assert!(html.contains("apple-mobile-web-app-capable")); // 断言校验结果
        assert!(html.contains("apple-touch-icon")); // 断言校验结果
        assert!(html.contains("kb-button")); // 断言校验结果
        assert!(html.contains("touch-hints")); // 断言校验结果

        server.abort(); // 执行语句
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn browser_websocket_origins_are_same_origin_unless_allowlisted() { // 定义函数 browser_websocket_origins_are_same_origin_unless_allowlisted
        let mut headers = HeaderMap::new(); // 声明可变变量 headers
        assert!(websocket_origin_allowed(&headers, &[])); // 断言校验结果

        headers.insert(header::HOST, HeaderValue::from_static("desk.example.com")); // 执行语句
        headers.insert( // 执行语句
            header::ORIGIN, // 字段/参数 header
            HeaderValue::from_static("https://desk.example.com"), // 执行语句
        ); // 执行语句
        assert!(websocket_origin_allowed(&headers, &[])); // 断言校验结果

        headers.insert( // 执行语句
            header::ORIGIN, // 字段/参数 header
            HeaderValue::from_static("https://evil.example"), // 执行语句
        ); // 执行语句
        assert!(!websocket_origin_allowed(&headers, &[])); // 断言校验结果
        assert!(websocket_origin_allowed( // 断言校验结果
            &headers, // 执行语句
            &["https://evil.example".to_string()] // 执行语句
        )); // 执行语句

        headers.insert(header::HOST, HeaderValue::from_static("127.0.0.1:17965")); // 执行语句
        headers.insert( // 执行语句
            header::ORIGIN, // 字段/参数 header
            HeaderValue::from_static("http://127.0.0.1:17965"), // 执行语句
        ); // 执行语句
        assert!(websocket_origin_allowed(&headers, &[])); // 断言校验结果

        headers.insert( // 执行语句
            header::ORIGIN, // 字段/参数 header
            HeaderValue::from_static("http://127.0.0.1:18000"), // 执行语句
        ); // 执行语句
        assert!(!websocket_origin_allowed(&headers, &[])); // 断言校验结果

        headers.insert(header::HOST, HeaderValue::from_static("desk.example.com")); // 执行语句
        headers.insert( // 执行语句
            header::ORIGIN, // 字段/参数 header
            HeaderValue::from_static("https://desk.example.com:443"), // 执行语句
        ); // 执行语句
        assert!(websocket_origin_allowed(&headers, &[])); // 断言校验结果
    } // 结束代码块

    #[tokio::test] // 异步单元测试标记
    async fn status_endpoint_reports_counts_without_room_codes_or_secrets() { // 定义异步函数 status_endpoint_reports_counts_without_room_codes_or_secrets
        let state = AppState::new(4); // 绑定变量 state
        let (host_tx, _host_rx) = mpsc::channel(8); // 解构绑定变量
        let (ctrl_tx, _ctrl_rx) = mpsc::channel(8); // 解构绑定变量
        let ip: IpAddr = "127.0.0.1".parse().unwrap(); // 绑定变量 ip
        create_room(&state, "123456789", &host_tx, ip).unwrap(); // 调用 create_room
        join_room(&state, "123456789", &ctrl_tx, ip).unwrap(); // 调用 join_room
        let (addr, server) = spawn_http_server(state).await; // 解构绑定变量

        let response = reqwest::get(format!("http://{addr}/api/status")) // 绑定变量 response
            .await // 等待异步操作完成
            .unwrap(); // 提取结果值
        assert_eq!(response.status(), StatusCode::OK); // 断言校验结果
        let body = response.text().await.unwrap(); // 绑定变量 body
        assert!(!body.contains("123456789")); // 断言校验结果
        assert!(!body.to_lowercase().contains("password")); // 断言校验结果
        assert!(!body.to_lowercase().contains("psk")); // 断言校验结果
        let status: serde_json::Value = serde_json::from_str(&body).unwrap(); // 绑定变量 status
        assert_eq!(status["service"], "aurora-server"); // 断言校验结果
        assert_eq!(status["protocol"], PROTOCOL_VERSION); // 断言校验结果
        assert_eq!(status["rooms"], 1); // 断言校验结果
        assert_eq!(status["max_rooms"], 4); // 断言校验结果
        assert_eq!(status["hosts"], 1); // 断言校验结果
        assert_eq!(status["controllers"], 1); // 断言校验结果
        assert_eq!(status["p2p"]["enabled"], false); // 断言校验结果
        assert!(status["uptime_secs"].as_u64().is_some()); // 断言校验结果
        assert!(status["last_activity_secs"].as_u64().is_some()); // 断言校验结果

        let info: serde_json::Value = reqwest::get(format!("http://{addr}/api/info")) // 绑定变量 info
            .await // 等待异步操作完成
            .unwrap() // 提取结果值
            .json() // 调用方法 json
            .await // 等待异步操作完成
            .unwrap(); // 提取结果值
        assert_eq!(info["service"], "aurora-server"); // 断言校验结果
        assert_eq!(info["protocol"], PROTOCOL_VERSION); // 断言校验结果

        server.abort(); // 执行语句
    } // 结束代码块

    fn admin_state(max_rooms: usize) -> AppState { // 定义函数 admin_state
        AppState::with_admin( // 执行语句
            max_rooms, // 传入或列举 max_rooms
            AdminAuth::enabled("operator".into(), "correct horse battery staple".into()), // 执行语句
        ) // 结束代码块
    } // 结束代码块

    async fn login_admin( // 定义异步函数 login_admin
        client: &reqwest::Client, // 字段/参数 client
        addr: SocketAddr, // 字段/参数 addr
        username: &str, // 字段/参数 username
        password: &str, // 字段/参数 password
    ) -> (StatusCode, Option<String>) { // 执行语句
        let response = client // 绑定变量 response
            .post(format!("http://{addr}/api/admin/login")) // 调用方法 post
            .json(&serde_json::json!({ // 调用方法 json
                "username": username, // 执行语句
                "password": password, // 执行语句
            })) // 执行语句
            .send() // 调用方法 send
            .await // 等待异步操作完成
            .unwrap(); // 提取结果值
        let status = response.status(); // 绑定变量 status
        let cookie = response // 绑定变量 cookie
            .headers() // 调用方法 headers
            .get(header::SET_COOKIE) // 调用方法 get
            .and_then(|value| value.to_str().ok()) // 映射转换值
            .and_then(|value| value.split(';').next()) // 映射转换值
            .map(str::to_string); // 映射转换值
        (status, cookie) // 执行语句
    } // 结束代码块

    #[tokio::test] // 异步单元测试标记
    async fn admin_login_protects_live_client_inventory_and_remote_handoff() { // 定义异步函数 admin_login_protects_live_client_inventory_and_remote_handoff
        let state = admin_state(4); // 绑定变量 state
        let (host_tx, _host_rx) = mpsc::channel(8); // 解构绑定变量
        let (ctrl_tx, _ctrl_rx) = mpsc::channel(8); // 解构绑定变量
        create_room( // 调用 create_room
            &state, // 执行语句
            "123456789", // 执行语句
            &host_tx, // 执行语句
            "203.0.113.20".parse().unwrap(), // 执行语句
        ) // 结束代码块
        .unwrap(); // 提取结果值
        join_room( // 调用 join_room
            &state, // 执行语句
            "123456789", // 执行语句
            &ctrl_tx, // 执行语句
            "203.0.113.21".parse().unwrap(), // 执行语句
        ) // 结束代码块
        .unwrap(); // 提取结果值
        let (waiting_tx, _waiting_rx) = mpsc::channel(8); // 解构绑定变量
        create_room( // 调用 create_room
            &state, // 执行语句
            "987654321", // 执行语句
            &waiting_tx, // 执行语句
            "203.0.113.22".parse().unwrap(), // 执行语句
        ) // 结束代码块
        .unwrap(); // 提取结果值
        let (addr, server) = spawn_http_server(state).await; // 解构绑定变量
        let client = reqwest::Client::new(); // 绑定变量 client

        let unauthorized = client // 绑定变量 unauthorized
            .get(format!("http://{addr}/api/admin/overview")) // 调用方法 get
            .send() // 调用方法 send
            .await // 等待异步操作完成
            .unwrap(); // 提取结果值
        assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED); // 断言校验结果

        let (status, _) = login_admin(&client, addr, "operator", "wrong password value").await; // 解构绑定变量
        assert_eq!(status, StatusCode::UNAUTHORIZED); // 断言校验结果

        let (status, cookie) = // 解构绑定变量
            login_admin(&client, addr, "operator", "correct horse battery staple").await; // 调用 login_admin
        assert_eq!(status, StatusCode::OK); // 断言校验结果
        let cookie = cookie.expect("admin session cookie"); // 绑定变量 cookie
        assert!(cookie.starts_with("aurora_admin_session=")); // 断言校验结果
        assert!(!cookie.to_lowercase().contains("password")); // 断言校验结果

        let overview = client // 绑定变量 overview
            .get(format!("http://{addr}/api/admin/overview")) // 调用方法 get
            .header(header::COOKIE, &cookie) // 调用方法 header
            .send() // 调用方法 send
            .await // 等待异步操作完成
            .unwrap(); // 提取结果值
        assert_eq!(overview.status(), StatusCode::OK); // 断言校验结果
        assert_eq!( // 断言校验结果
            overview // 执行语句
                .headers() // 调用方法 headers
                .get(header::CACHE_CONTROL) // 调用方法 get
                .and_then(|value| value.to_str().ok()), // 映射转换值
            Some("no-store, private") // 构造有值选项
        ); // 执行语句
        let set_cookie = overview // 绑定变量 set_cookie
            .headers() // 调用方法 headers
            .get(header::SET_COOKIE) // 调用方法 get
            .and_then(|value| value.to_str().ok()) // 映射转换值
            .unwrap(); // 提取结果值
        assert!(set_cookie.contains("HttpOnly")); // 断言校验结果
        assert!(set_cookie.contains("SameSite=Strict")); // 断言校验结果
        let body = overview.text().await.unwrap(); // 绑定变量 body
        assert!(body.contains("123456789")); // 断言校验结果
        assert!(!body.to_lowercase().contains("password")); // 断言校验结果
        let value: serde_json::Value = serde_json::from_str(&body).unwrap(); // 绑定变量 value
        assert_eq!(value["status"]["hosts"], 2); // 断言校验结果
        assert_eq!(value["status"]["controllers"], 1); // 断言校验结果
        let sessions = value["sessions"].as_array().unwrap(); // 绑定变量 sessions
        assert_eq!(sessions.len(), 2); // 断言校验结果
        let connected = sessions // 绑定变量 connected
            .iter() // 调用方法 iter
            .find(|session| session["session_code"] == "123456789") // 调用方法 find
            .unwrap(); // 提取结果值
        assert_eq!(connected["can_control"], false); // 断言校验结果
        assert_eq!(connected["host"]["ip"], "203.0.113.20"); // 断言校验结果
        assert_eq!(connected["controller"]["ip"], "203.0.113.21"); // 断言校验结果
        let waiting = sessions // 绑定变量 waiting
            .iter() // 调用方法 iter
            .find(|session| session["session_code"] == "987654321") // 调用方法 find
            .unwrap(); // 提取结果值
        assert_eq!(waiting["can_control"], true); // 断言校验结果
        assert_eq!(waiting["host"]["ip"], "203.0.113.22"); // 断言校验结果
        assert!(waiting["controller"].is_null()); // 断言校验结果

        let logout = client // 绑定变量 logout
            .post(format!("http://{addr}/api/admin/logout")) // 调用方法 post
            .header(header::COOKIE, &cookie) // 调用方法 header
            .send() // 调用方法 send
            .await // 等待异步操作完成
            .unwrap(); // 提取结果值
        assert_eq!(logout.status(), StatusCode::OK); // 断言校验结果
        assert!(logout // 断言校验结果
            .headers() // 调用方法 headers
            .get(header::SET_COOKIE) // 调用方法 get
            .and_then(|value| value.to_str().ok()) // 映射转换值
            .unwrap() // 提取结果值
            .contains("Max-Age=0")); // 调用方法 contains
        let after_logout = client // 绑定变量 after_logout
            .get(format!("http://{addr}/api/admin/overview")) // 调用方法 get
            .header(header::COOKIE, cookie) // 调用方法 header
            .send() // 调用方法 send
            .await // 等待异步操作完成
            .unwrap(); // 提取结果值
        assert_eq!(after_logout.status(), StatusCode::UNAUTHORIZED); // 断言校验结果

        server.abort(); // 执行语句
    } // 结束代码块

    #[tokio::test] // 异步单元测试标记
    async fn admin_session_reports_disabled_when_password_is_not_configured() { // 定义异步函数 admin_session_reports_disabled_when_password_is_not_configured
        let (addr, server) = spawn_http_server(AppState::new(4)).await; // 解构绑定变量
        let session: serde_json::Value = reqwest::get(format!("http://{addr}/api/admin/session")) // 绑定变量 session
            .await // 等待异步操作完成
            .unwrap() // 提取结果值
            .json() // 调用方法 json
            .await // 等待异步操作完成
            .unwrap(); // 提取结果值
        assert_eq!(session["enabled"], false); // 断言校验结果
        assert_eq!(session["authenticated"], false); // 断言校验结果

        let login = reqwest::Client::new() // 绑定变量 login
            .post(format!("http://{addr}/api/admin/login")) // 调用方法 post
            .json(&serde_json::json!({ // 调用方法 json
                "username": "admin", // 执行语句
                "password": "correct horse battery staple", // 执行语句
            })) // 执行语句
            .send() // 调用方法 send
            .await // 等待异步操作完成
            .unwrap(); // 提取结果值
        assert_eq!(login.status(), StatusCode::SERVICE_UNAVAILABLE); // 断言校验结果
        server.abort(); // 执行语句
    } // 结束代码块

    #[tokio::test] // 异步单元测试标记
    async fn admin_cookie_is_marked_secure_only_for_trusted_https_proxy() { // 定义异步函数 admin_cookie_is_marked_secure_only_for_trusted_https_proxy
        let admin = AdminAuth::enabled("operator".into(), "correct horse battery staple".into()); // 绑定变量 admin
        let state = AppState::build(4, true, None, admin, Vec::new()); // 绑定变量 state
        let (addr, server) = spawn_http_server(state).await; // 解构绑定变量
        let client = reqwest::Client::new(); // 绑定变量 client
        let response = client // 绑定变量 response
            .post(format!("http://{addr}/api/admin/login")) // 调用方法 post
            .header("x-forwarded-proto", "https") // 调用方法 header
            .json(&serde_json::json!({ // 调用方法 json
                "username": "operator", // 执行语句
                "password": "correct horse battery staple", // 执行语句
            })) // 执行语句
            .send() // 调用方法 send
            .await // 等待异步操作完成
            .unwrap(); // 提取结果值
        assert_eq!(response.status(), StatusCode::OK); // 断言校验结果
        assert!(response // 断言校验结果
            .headers() // 调用方法 headers
            .get(header::SET_COOKIE) // 调用方法 get
            .and_then(|value| value.to_str().ok()) // 映射转换值
            .unwrap() // 提取结果值
            .contains("Secure")); // 调用方法 contains
        server.abort(); // 执行语句
    } // 结束代码块

    #[tokio::test] // 异步单元测试标记
    async fn admin_default_admin_login_and_password_change_succeed() { // 定义异步函数 admin_default_admin_login_and_password_change_succeed
        let tmp = std::env::temp_dir().join("aurora-main-test-admin-default.hash"); // 绑定变量 tmp
        let _ = std::fs::remove_file(&tmp); // 绑定变量 _
        let admin = AdminAuth::with_default_password("admin".into(), tmp.clone()); // 绑定变量 admin
        let (addr, server) = spawn_http_server(AppState::with_admin(4, admin)).await; // 解构绑定变量
        let client = reqwest::Client::new(); // 绑定变量 client

        let (status, cookie) = login_admin(&client, addr, "admin", "admin").await; // 解构绑定变量
        assert_eq!(status, StatusCode::OK); // 断言校验结果
        let cookie = cookie.expect("admin session cookie"); // 绑定变量 cookie
        let cookie_pair = cookie.split(';').next().unwrap(); // 绑定变量 cookie_pair

        let change = client // 绑定变量 change
            .post(format!("http://{addr}/api/admin/change-password")) // 调用方法 post
            .header(header::COOKIE, cookie_pair) // 调用方法 header
            .json(&serde_json::json!({ // 调用方法 json
                "old_password": "admin", // 执行语句
                "new_password": "newpass", // 执行语句
            })) // 执行语句
            .send() // 调用方法 send
            .await // 等待异步操作完成
            .unwrap(); // 提取结果值
        assert_eq!(change.status(), StatusCode::OK); // 断言校验结果

        let (old_status, _) = login_admin(&client, addr, "admin", "admin").await; // 解构绑定变量
        assert_eq!(old_status, StatusCode::UNAUTHORIZED); // 断言校验结果

        let (new_status, _) = login_admin(&client, addr, "admin", "newpass").await; // 解构绑定变量
        assert_eq!(new_status, StatusCode::OK); // 断言校验结果

        server.abort(); // 执行语句
        let _ = std::fs::remove_file(&tmp); // 绑定变量 _
    } // 结束代码块

    #[tokio::test] // 异步单元测试标记
    async fn concurrent_status_requests_are_independent() { // 定义异步函数 concurrent_status_requests_are_independent
        let state = AppState::new(8); // 绑定变量 state
        let (host_tx, _host_rx) = mpsc::channel(8); // 解构绑定变量
        create_room( // 调用 create_room
            &state, // 执行语句
            "123456789", // 执行语句
            &host_tx, // 执行语句
            "127.0.0.1".parse().unwrap(), // 执行语句
        ) // 结束代码块
        .unwrap(); // 提取结果值
        let (addr, server) = spawn_http_server(state).await; // 解构绑定变量
        let mut tasks = Vec::new(); // 声明可变变量 tasks
        for _ in 0..12 { // 遍历循环
            tasks.push(tokio::spawn(async move { // 执行语句
                let response = reqwest::get(format!("http://{addr}/api/status")) // 绑定变量 response
                    .await // 等待异步操作完成
                    .unwrap(); // 提取结果值
                assert_eq!(response.status(), StatusCode::OK); // 断言校验结果
                let value: serde_json::Value = response.json().await.unwrap(); // 绑定变量 value
                assert_eq!(value["rooms"], 1); // 断言校验结果
                assert_eq!(value["protocol"], PROTOCOL_VERSION); // 断言校验结果
            })); // 执行语句
        } // 结束代码块
        for task in tasks { // 遍历循环
            task.await.unwrap(); // 执行语句
        } // 结束代码块
        server.abort(); // 执行语句
    } // 结束代码块
} // 结束代码块
